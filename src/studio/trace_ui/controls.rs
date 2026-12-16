use super::*;
use crate::icons::Icon;

pub(super) fn reset(ui: &mut egui::Ui, label: &str, value: &mut f64, default: f64) {
    let tip = format!("{} · {label}", tr("Reset"));
    if ui
        .add_enabled_ui(*value != default, |ui| {
            theme::icon_button(ui, Icon::Refresh, &tip, false, 22.)
        })
        .inner
        .clicked()
    {
        *value = default;
    }
}

pub(super) fn slider(
    f: &mut theme::Form,
    label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
    default: f64,
) -> egui::Response {
    f.row(label, |ui, l| {
        ui.spacing_mut().slider_width = 100.;
        ui.spacing_mut().item_spacing.x = space::XS;
        let response = ui
            .add(
                egui::Slider::new(value, range)
                    .step_by(1.)
                    .fixed_decimals(0)
                    .suffix(suffix),
            )
            .labelled_by(l);
        reset(ui, label, value, default);
        response
    })
}

impl TraceUi {
    pub(super) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        thread_choices: &[(Option<crate::palettes::Source>, String)],
    ) {
        ui.set_width(OPTIONS_WIDTH - 14.);
        ui.spacing_mut().item_spacing.y = space::S;
        // (A line drawing is shapes of another kind, with settings of its
        // own: chosen here, above them.)
        let mut kind = (self.mode, self.mode == Mode::Shapes && self.drawing);
        if theme::segmented(
            ui,
            "trace-mode",
            &mut kind,
            &[
                ((Mode::Shapes, false), tr("Shapes")),
                ((Mode::Photo, false), tr("Photo")),
                ((Mode::Shapes, true), tr("Line Drawing")),
            ],
        ) {
            (self.mode, self.drawing) = kind;
            if !self.cropping {
                self.view = View::Result;
            }
        }
        ui.add_space(space::S);
        if self.mode == Mode::Photo {
            let by_color = !self.finds_subject() || matches!(self.mask.raw.get(), Some(Err(_)));
            photo_options(
                ui,
                &mut self.opts.width_mm,
                &mut self.flash,
                self.aspect,
                by_color,
                self.editing.is_some(),
            );
        } else {
            self.shape_options(ui, thread_choices);
        }
        ui.add_space(space::S);
        if self.mode == Mode::Shapes {
            let o = &mut self.opts;
            if !self.drawing {
                ui.checkbox(&mut o.lines, tr("Sew thin lines as lines"));
            }
            ui.checkbox(&mut o.sewing_order, tr("Order for sewing")).on_hover_text(tr(
                "Areas first, then outlines, then the border, each thread in one go and its pieces one object: fewer thread changes and trims. Off: every traced piece its own object, in the order traced: the most detail, and more changes and trims.",
            ));
        }
        self.background(ui);
        if self.mode == Mode::Photo {
            ui.add_space(space::S);
            theme::caption(
                ui,
                tr(
                    "One thread in rows across the photo: wide where it's dark, a single line where it's light. Resize it or change these in the Stitch panel, and it's sewn again.",
                ),
            );
        }
    }

    /// One choice, however it's done: a plain background goes by its
    /// color, and from any other the subject is cut out.
    fn background(&mut self, ui: &mut egui::Ui) {
        let mut on = match self.mode {
            Mode::Shapes => self.opts.remove_background,
            Mode::Photo => self.flash.remove_background,
        };
        if ui.checkbox(&mut on, tr("Remove background")).changed() {
            self.opts.remove_background = on;
            self.flash.remove_background = on;
            if !self.cropping {
                self.view = View::Result;
            }
        }
        if on {
            theme::under_checkbox(ui, |ui| {
                self.model_controls(ui);
                if self.source().is_some_and(|s| s.cut == Some(Cut::Nothing)) {
                    theme::caption(
                        ui,
                        tr("No separate background found. The whole picture is kept."),
                    );
                }
            });
        }
    }

    pub(super) fn mask_controls(&mut self, ui: &mut egui::Ui) {
        // Preserve the soft mask on the automatic path until cleanup is requested.
        let defaults = MaskOptions::default();
        // (One form with the model above it: the labels in its column, the
        // checkboxes in its controls'.)
        theme::form_under(ui, "trace-mask", 1, |f| {
            let mut enabled = self.cleanup.is_some();
            f.row(tr("Mask"), |ui, _| {
                if ui.checkbox(&mut enabled, tr("Clean up")).changed() {
                    self.cleanup = enabled.then(MaskOptions::default);
                }
            });
            let Some(a) = &mut self.cleanup else { return };
            slider(f, tr("Strength"), &mut a.strength, 0.0..=254.0, "", defaults.strength);
            slider(f, tr("Fill gaps"), &mut a.fill_gaps, 0.0..=40.0, " px", defaults.fill_gaps);
            f.row("", |ui, _| {
                ui.checkbox(&mut a.keep_all, tr("Keep detached parts"));
            });
            if a.keep_all {
                // (Short: a longer label would move every control over.)
                f.row(tr("Smallest"), |ui, l| {
                    ui.add(
                        egui::DragValue::new(&mut a.min_area)
                            .range(0.0..=10_000_000.0)
                            .speed(10.)
                            .fixed_decimals(0)
                            .suffix(" px"),
                    )
                    .labelled_by(l);
                    reset(ui, tr("Smallest part"), &mut a.min_area, defaults.min_area);
                });
            }
        });
    }

    fn shape_options(
        &mut self,
        ui: &mut egui::Ui,
        thread_choices: &[(Option<crate::palettes::Source>, String)],
    ) {
        let o = &mut self.opts;
        let defaults = TraceOptions::default();
        theme::form(ui, "trace-form", |f| {
            if self.drawing {
                f.row(tr("Stitch"), |ui, _| {
                    theme::segmented(
                        ui,
                        "line-stitch",
                        &mut self.satin,
                        &[(false, tr("Run")), (true, tr("Satin"))],
                    );
                });
                if self.satin {
                    f.row(tr("Satin width"), |ui, l| {
                        ui.add(crate::units::drag_mm(&mut self.satin_mm, 0.5..=5.0, 0.1))
                            .labelled_by(l);
                        reset(ui, tr("Satin width"), &mut self.satin_mm, 1.5);
                    });
                }
                self.line_settings.method_row(f);
                if self.line_settings.method.is_none() {
                    slider(
                        f,
                        tr("Threshold"),
                        &mut self.threshold,
                        1.0..=255.0,
                        "",
                        128.,
                    );
                }
            } else {
                f.row(tr("Colors"), |ui, l| {
                    let label = |n: u32| {
                        if n == 0 {
                            tr("Auto").to_string()
                        } else {
                            n.to_string()
                        }
                    };
                    egui::ComboBox::from_id_salt("trace-colors")
                        .width(80.0)
                        .selected_text(label(o.colors))
                        .show_ui(ui, |ui| {
                            for n in [0, 2, 3, 4, 5, 6, 7, 8, 10] {
                                ui.selectable_value(&mut o.colors, n, label(n));
                            }
                        })
                        .response
                        .labelled_by(l);
                });
            }
            f.row(tr("Threads"), |ui, l| {
                let name = |s: Option<crate::palettes::Source>| {
                    thread_choices
                        .iter()
                        .find(|(c, _)| *c == s)
                        .map(|(_, n)| n.clone())
                        .unwrap_or_default()
                };
                egui::ComboBox::from_id_salt("trace-threads")
                    .width(ui.available_width())
                    .height(360.0)
                    .selected_text(name(self.threads))
                    .truncate()
                    .show_ui(ui, |ui| {
                        for (k, (c, n)) in thread_choices.iter().enumerate() {
                            // (The picture's own, the charts, your palettes.)
                            if k == 1 || matches!(c, Some(crate::palettes::Source::Mine(0))) {
                                ui.separator();
                            }
                            if ui.selectable_value(&mut self.threads, *c, n).clicked() {
                                // Drop any embedded palette when choosing new threads.
                                o.threads.clear();
                            }
                        }
                    })
                    .response
                    .labelled_by(l);
            });
            // Apply retains the existing frame. Resize it on the canvas.
            if self.editing.is_none() {
                f.row(tr("Width"), |ui, l| {
                    ui.add(crate::units::drag_mm(&mut o.width_mm, 5.0..=400.0, 0.5))
                        .labelled_by(l);
                    theme::caption(
                        ui,
                        format!("× {}", crate::units::fmt_mm(o.width_mm * self.aspect)),
                    );
                });
            }
            slider(
                f,
                tr("Detail"),
                &mut o.detail,
                0.0..=100.0,
                "%",
                defaults.detail,
            )
            .on_hover_text(tr(
                "Left for fewer points, right to keep closer to the original",
            ));
            f.row(tr("Ignore specks"), |ui, l| {
                ui.add(crate::units::drag_mm(&mut o.speckle_mm, 0.0..=10.0, 0.05))
                    .labelled_by(l);
                reset(
                    ui,
                    tr("Ignore specks"),
                    &mut o.speckle_mm,
                    defaults.speckle_mm,
                );
            });
            if o.lines || self.drawing {
                f.row(tr("Up to"), |ui, l| {
                    ui.add(crate::units::drag_mm(&mut o.line_width_mm, 0.3..=5.0, 0.05))
                        .labelled_by(l);
                    reset(
                        ui,
                        tr("Up to"),
                        &mut o.line_width_mm,
                        defaults.line_width_mm,
                    );
                });
            }
        });
        if self.drawing {
            self.line_settings.advanced(ui, o.detail);
        }
    }

    pub(super) fn reset(&mut self) {
        // (A placed trace's width is its crop's: `set_crop` sees to it.)
        let width = if self.editing.is_some() { self.opts.width_mm } else { self.initial_width };
        (self.opts, self.flash) = initial_options(&self.image, width, self.initial_dark);
        self.threads = self.initial_threads;
        self.edits = ImageEdits { crop: self.edits.crop, ..Default::default() };
        self.drawing = false;
        self.line_settings = Default::default();
        self.choose_model(None);
        self.satin = false;
        self.threshold = 128.;
        self.satin_mm = 1.5;
        self.view = View::Result;
        self.set_crop(None);
    }

    pub(super) fn set_crop(&mut self, crop: Option<[u32; 4]>) {
        let (w, h) = self.image.size();
        // A placed trace keeps its scale: less of the picture is a
        // smaller trace, not the same width of it drawn bigger.
        if self.editing.is_some() {
            let across = |c: Option<[u32; 4]>| c.map_or(w, |[x, _, r, _]| r - x);
            self.opts.width_mm *= f64::from(across(crop)) / f64::from(across(self.edits.crop));
        }
        self.edits.crop = crop;
        self.cropping = false;
        self.crop_drag = None;
        let [x, y, r, b] = crop.unwrap_or([0, 0, w, h]);
        self.aspect = f64::from(b - y) / f64::from(r - x);
    }

    /// The picture's own colors, in a popover from the button on it.
    fn edit_controls(&mut self, ui: &mut egui::Ui) {
        theme::form(ui, "trace-edit", |f| {
            for (label, value, most, suffix) in [
                (tr("Hue"), &mut self.edits.hue, 180., "°"),
                (tr("Saturation"), &mut self.edits.saturation, 100., "%"),
                (tr("Brightness"), &mut self.edits.brightness, 100., "%"),
            ] {
                slider(f, label, value, -most..=most, suffix, 0.);
            }
        });
    }

    /// The buttons on the picture that change it: its colors, in the
    /// corner, then the crop (and the crop's reset, which comes and goes
    /// at the end, so the others stay where they are).
    pub(super) fn picture_tools(&mut self, ui: &mut egui::Ui, preview: egui::Rect) {
        // Paint over the preview without consuming any of its layout space.
        let center = preview.right_bottom() - Vec2::splat(25.);
        if self.cropping {
            self.crop_tools(ui, preview);
            return;
        }
        let tool = |at, name: &str, active| {
            let rect = egui::Rect::from_center_size(at, Vec2::splat(30.));
            let response = ui
                .interact(
                    rect,
                    ui.scope_id().with(name),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(name);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, name)
            });
            let fill = if active {
                theme::pal_ui(ui).accent
            } else {
                Color32::from_black_alpha(if response.hovered() { 213 } else { 155 })
            };
            ui.painter().rect_filled(rect, 7., fill);
            ui.painter().rect_stroke(
                rect,
                7.,
                egui::Stroke::new(1., Color32::from_white_alpha(85)),
                egui::StrokeKind::Inside,
            );
            response
        };
        let open = egui::Popup::is_id_open(ui.ctx(), ui.scope_id().with("trace-edit-popup"));
        let edit = tool(center, tr("Edit image"), open);
        crate::icons::paint(ui.painter(), edit.rect.shrink(7.), Icon::ViewOptions, Color32::WHITE);
        // (A dot while they're not as in the picture.)
        let ImageEdits { hue, saturation, brightness, .. } = self.edits;
        if [hue, saturation, brightness] != [0.; 3] {
            let at = edit.rect.right_top() + egui::vec2(-4., 4.);
            ui.painter().circle(at, 4., theme::pal_ui(ui).accent, egui::Stroke::new(1., Color32::WHITE));
        }
        if edit.clicked() {
            // (It isn't seen on the original.)
            if self.view == View::Original {
                self.view = View::Edited;
            }
        }
        egui::Popup::menu(&edit)
            .id(ui.scope_id().with("trace-edit-popup"))
            // (Down from the button and right of the picture, so it hides
            // none of that, nor the buttons along the bottom.)
            .align(egui::RectAlign::RIGHT_START)
            .gap(preview.right() - edit.rect.right() + space::S)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(OPTIONS_WIDTH - 14.);
                self.edit_controls(ui);
            });
        let center = center - egui::vec2(36., 0.);
        let crop = tool(center, tr("Crop"), false);
        for sign in [1., -1.] {
            let corner = center + egui::vec2(-5., 5.) * sign;
            for offset in [egui::vec2(13., 0.), egui::vec2(0., -13.)] {
                ui.painter().line_segment(
                    [corner, corner + offset * sign],
                    egui::Stroke::new(1.8, Color32::WHITE),
                );
            }
        }
        if crop.clicked() {
            self.start_crop();
        }
        if self.edits.crop.is_some() {
            let reset = tool(
                center - egui::vec2(36., 0.),
                &format!("{} · {}", tr("Reset"), tr("Crop")),
                false,
            );
            crate::icons::paint(
                ui.painter(),
                reset.rect.shrink(7.),
                Icon::Refresh,
                Color32::WHITE,
            );
            if reset.clicked() {
                self.set_crop(None);
                self.view = View::Result;
            }
        }
    }

    /// While cropping, in the place of the picture's other buttons: Done,
    /// and before it the box's reset once it's not round all of it.
    fn crop_tools(&mut self, ui: &mut egui::Ui, preview: egui::Rect) {
        let button = |right: f32, text: &str, name: &str, fill: Option<Color32>| {
            let words = ui.painter().layout_no_wrap(text.into(), egui::FontId::proportional(13.), Color32::WHITE);
            let size = egui::vec2(words.size().x + 24., 30.);
            let rect = egui::Rect::from_min_size(egui::pos2(right - size.x, preview.bottom() - 40.), size);
            let r = ui
                .interact(rect, ui.scope_id().with(("crop", name)), egui::Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
            let fill = fill.unwrap_or(Color32::from_black_alpha(if r.hovered() { 213 } else { 155 }));
            ui.painter().rect_filled(rect, 7., fill);
            ui.painter().rect_stroke(
                rect,
                7.,
                egui::Stroke::new(1., Color32::from_white_alpha(85)),
                egui::StrokeKind::Inside,
            );
            ui.painter().galley(rect.center() - words.size() / 2., words, Color32::WHITE);
            r
        };
        let done = button(preview.right() - 10., tr("Done"), tr("Done"), Some(theme::pal_ui(ui).accent));
        let mut buttons = vec![done.rect];
        if self.crop_box != WHOLE && self.crop_drag.is_none() {
            let name = format!("{} · {}", tr("Reset"), tr("Crop"));
            let reset = button(done.rect.left() - 6., tr("Reset"), &name, None);
            buttons.push(reset.rect);
            if reset.clicked() {
                self.crop_box = WHOLE;
            }
        }
        self.handles_over(ui, &buttons);
        if done.clicked() {
            self.finish_crop();
        }
    }

    /// The crop box goes over the whole picture, where it was left or
    /// round all of it.
    fn start_crop(&mut self) {
        let (w, h) = self.image.size();
        let (w, h) = (w as f32, h as f32);
        self.crop_box = self.edits.crop.map_or(WHOLE, |[l, t, r, b]| {
            [l as f32 / w, t as f32 / h, r as f32 / w, b as f32 / h]
        });
        self.crop_drag = None;
        self.cropping = true;
        self.view = View::Original;
    }

    /// Done: the picture's cut down to the box.
    pub(super) fn finish_crop(&mut self) {
        let (w, h) = self.image.size();
        let [l, t, r, b] = self.crop_box;
        // (To the nearest pixel, and one at least.)
        let px = |v: f32, of: u32| ((v * of as f32).round() as u32).min(of);
        let (l, t) = (px(l, w).min(w - 1), px(t, h).min(h - 1));
        let crop = [l, t, px(r, w).max(l + 1), px(b, h).max(t + 1)];
        let crop = (crop != [0, 0, w, h]).then_some(crop);
        let changed = crop != self.edits.crop;
        self.set_crop(crop);
        self.view = if changed && crop.is_some() { View::Edited } else { View::Result };
    }

    /// The crop box over the whole picture, drawn at `img`: what's outside
    /// it dimmed, a handle at each corner and side. A handle or side drags
    /// that, inside the box moves it, outside draws a new one.
    pub(super) fn drag_crop(&mut self, ui: &mut egui::Ui, img: egui::Rect) {
        let r = ui.interact(img.expand(GRAB), ui.scope_id().with("trace-crop"), egui::Sense::drag());
        self.follow_crop(ui, img, &r);
        let keep = crop_on_screen(img, self.crop_box);
        let painter = ui.painter();
        let pos = egui::pos2;
        for part in [
            egui::Rect::from_min_max(img.min, pos(img.max.x, keep.min.y)),
            egui::Rect::from_min_max(pos(img.min.x, keep.max.y), img.max),
            egui::Rect::from_min_max(pos(img.min.x, keep.min.y), pos(keep.min.x, keep.max.y)),
            egui::Rect::from_min_max(pos(keep.max.x, keep.min.y), pos(img.max.x, keep.max.y)),
        ] {
            painter.rect_filled(part, 0., Color32::from_black_alpha(150));
        }
        painter.rect_stroke(keep, 0., egui::Stroke::new(1.5, CROP_COLOR), egui::StrokeKind::Middle);
        self.crop_img = img;
        for p in handles(keep) {
            paint_handle(painter, p);
        }
    }

    /// The handles that are on one of `buttons`, over it: they'd be out of
    /// sight and reach under it.
    fn handles_over(&mut self, ui: &mut egui::Ui, buttons: &[egui::Rect]) {
        let img = self.crop_img;
        for (k, p) in handles(crop_on_screen(img, self.crop_box)).into_iter().enumerate() {
            let at = egui::Rect::from_center_size(p, Vec2::splat(HANDLE + 4.));
            // (And the one in hand, wherever it's gone since.)
            let id = ui.scope_id().with(("trace-crop-handle", k));
            if buttons.iter().any(|b| b.intersects(at)) || ui.ctx().is_being_dragged(id) {
                let r = ui.interact(at, id, egui::Sense::drag());
                self.follow_crop(ui, img, &r);
                paint_handle(ui.painter(), p);
            }
        }
    }

    /// Take what's dragged by `r` of the crop box over the picture at `img`.
    fn follow_crop(&mut self, ui: &egui::Ui, img: egui::Rect, r: &egui::Response) {
        let at = |p: egui::Pos2| {
            let v = (p - img.min) / img.size();
            egui::pos2(v.x.clamp(0., 1.), v.y.clamp(0., 1.))
        };
        let on_screen = |c| crop_on_screen(img, c);
        if r.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let was = self.crop_box;
            self.crop_drag = Some(CropDrag { grab: grab_at(p, on_screen(was), was == WHOLE), from: at(p), was });
        }
        if r.dragged()
            && let (Some(d), Some(p)) = (self.crop_drag, r.interact_pointer_pos())
        {
            self.crop_box = d.to(at(p));
        }
        if r.drag_stopped()
            && let Some(d) = self.crop_drag.take()
        {
            // (A click, or a box dragged shut, leaves it as it was.)
            let size = on_screen(self.crop_box).size();
            if size.x < 4. || size.y < 4. {
                self.crop_box = d.was;
            }
        }
        // The pointer says what a drag takes hold of.
        let grab = self.crop_drag.map(|d| d.grab).or_else(|| {
            Some(grab_at(r.hover_pos()?, on_screen(self.crop_box), self.crop_box == WHOLE))
        });
        if let Some(grab) = grab {
            use egui::CursorIcon as C;
            ui.ctx().set_cursor_icon(match grab {
                Grab::New => C::Crosshair,
                Grab::Move => C::Move,
                Grab::Sides { l, t, r, b } if (l && t) || (r && b) => C::ResizeNwSe,
                Grab::Sides { l, t, r, b } if (r && t) || (l && b) => C::ResizeNeSw,
                Grab::Sides { l, r, .. } if l || r => C::ResizeHorizontal,
                Grab::Sides { .. } => C::ResizeVertical,
            });
        }
    }
}

/// The crop box round the whole picture.
pub(super) const WHOLE: [f32; 4] = [0., 0., 1., 1.];
/// The crop box and its handles, yellow to show on any picture.
const CROP_COLOR: Color32 = Color32::from_rgb(0xff, 0xd4, 0x00);
const HANDLE: f32 = 9.;
/// How near a side or handle, on screen, a drag takes hold of it.
const GRAB: f32 = 8.;

/// The box `c` over the picture at `img`.
fn crop_on_screen(img: egui::Rect, [l, t, r, b]: [f32; 4]) -> egui::Rect {
    egui::Rect::from_min_max(img.lerp_inside(egui::vec2(l, t)), img.lerp_inside(egui::vec2(r, b)))
}

/// Where the handles of the box at `k` are: its corners and sides.
fn handles(k: egui::Rect) -> [egui::Pos2; 8] {
    [
        k.left_top(),
        k.center_top(),
        k.right_top(),
        k.right_center(),
        k.right_bottom(),
        k.center_bottom(),
        k.left_bottom(),
        k.left_center(),
    ]
}

fn paint_handle(painter: &egui::Painter, p: egui::Pos2) {
    let r = egui::Rect::from_center_size(p, Vec2::splat(HANDLE));
    painter.rect_filled(r, 0., CROP_COLOR);
    painter.rect_stroke(r, 0., egui::Stroke::new(1., Color32::from_gray(34)), egui::StrokeKind::Inside);
}

/// What a drag on the crop box takes hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// A new box, from where it started.
    New,
    /// The box, moved whole.
    Move,
    /// Its sides (two, at a corner).
    Sides { l: bool, t: bool, r: bool, b: bool },
}

/// The crop box being dragged: by what, from where, and as it was.
#[derive(Clone, Copy, Debug)]
pub(super) struct CropDrag {
    grab: Grab,
    from: egui::Pos2,
    was: [f32; 4],
}

impl CropDrag {
    /// The box with the pointer at `to`.
    fn to(&self, to: egui::Pos2) -> [f32; 4] {
        let [l, t, r, b] = self.was;
        let [x0, y0, x1, y1] = match self.grab {
            Grab::New => [self.from.x, self.from.y, to.x, to.y],
            Grab::Move => {
                let dx = (to.x - self.from.x).clamp(-l, 1. - r);
                let dy = (to.y - self.from.y).clamp(-t, 1. - b);
                [l + dx, t + dy, r + dx, b + dy]
            }
            Grab::Sides { l: gl, t: gt, r: gr, b: gb } => [
                if gl { to.x } else { l },
                if gt { to.y } else { t },
                if gr { to.x } else { r },
                if gb { to.y } else { b },
            ],
        };
        // (Whichever way it was dragged.)
        [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
    }
}

/// What a press at `p` takes hold of, with the box on screen at `k`.
/// `whole`: it's round the whole picture, with nowhere to move to, so a
/// drag across it draws a new one.
fn grab_at(p: egui::Pos2, k: egui::Rect, whole: bool) -> Grab {
    if !k.expand(GRAB).contains(p) {
        return Grab::New;
    }
    // (The nearer side, of a box narrower than the reach.)
    let near = |v: f32, side: f32, other: f32| {
        (v - side).abs() <= GRAB && (v - side).abs() <= (v - other).abs()
    };
    let (l, t) = (near(p.x, k.min.x, k.max.x), near(p.y, k.min.y, k.max.y));
    let r = !l && near(p.x, k.max.x, k.min.x);
    let b = !t && near(p.y, k.max.y, k.min.y);
    if l || t || r || b {
        Grab::Sides { l, t, r, b }
    } else if whole {
        Grab::New
    } else {
        Grab::Move
    }
}
