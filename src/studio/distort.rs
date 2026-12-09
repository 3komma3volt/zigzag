//! Object › Distort & Transform: Illustrator's seven effects (Free Distort,
//! Pucker & Bloat, Roughen, Transform, Tweak, Twist, Zig Zag), each a
//! window that previews on the canvas as its settings change. The geometry
//! is VectorCraft's (`zigzag::distort`); the effect stays with the path it
//! distorts (`zigzag::document`'s `effects`), so opening the window again
//! changes it rather than distorting what it drew.
//!
//! The preview is drawn into the shapes alone (the SVG is written once, on
//! OK), and only when a setting has changed: dragging a slider reads no XML.

use crate::app::Studio;
use crate::dialog;
use eframe::egui::{self, Key, Pos2, Rect, Sense, Stroke, Vec2};
use zigzag::distort::{self, Effect, Kind, MAX_ANCHORS, UNIT_BOX};
use zigzag::document::{Across, Document, EffectTarget, effect_bounds};
use zigzag::geom::{Bounds, P};
use zigzag::{i18n::tr, i18n::trc, tr, trn};

/// An effect's name (English: translate it where it's shown).
pub fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::FreeDistort => "Free Distort",
        Kind::PuckerBloat => "Pucker & Bloat",
        Kind::Roughen => "Roughen",
        Kind::Transform => "Transform",
        Kind::Tweak => "Tweak",
        Kind::Twist => "Twist",
        Kind::ZigZag => "Zig Zag",
    }
}

/// Its item in the menu.
pub fn menu_label(kind: Kind) -> &'static str {
    match kind {
        Kind::FreeDistort => "Free Distort…",
        Kind::PuckerBloat => "Pucker & Bloat…",
        Kind::Roughen => "Roughen…",
        Kind::Transform => "Transform…",
        Kind::Tweak => "Tweak…",
        Kind::Twist => "Twist…",
        Kind::ZigZag => "Zig Zag…",
    }
}

/// A Distort & Transform window: the effect as it's set (lengths in design
/// units), and the document before the preview (Cancel puts it back; OK
/// makes the change one undo step).
#[derive(Clone)]
pub struct DistortDialog {
    pub effect: Effect,
    /// Each path by its own bounds, or all as one shape.
    pub across: Across,
    base: Document,
    indices: Vec<usize>,
    targets: Vec<EffectTarget>,
    /// What the canvas shows (`None`: the document as it is).
    shown: Option<(Effect, Across)>,
    /// What the paths had as the window opened, when they all had this
    /// effect: OK with nothing changed is no edit.
    opened: Option<(Effect, Across)>,
    /// How many of the paths had an effect.
    had: usize,
    /// Another effect some of them had, which this one takes the place of.
    replaces: Option<Kind>,
    /// Points the paths have with the effect on.
    points: usize,
    /// Free Distort: the corner being dragged.
    grabbed: Option<usize>,
}

fn close(a: &Bounds, b: &Bounds) -> bool {
    a.min.dist(b.min) < 0.5 && a.max.dist(b.max) < 0.5
}

/// The bounds the paths' effects go by now, when they all say.
fn kept_across(targets: &[EffectTarget]) -> Option<Across> {
    let kept: Vec<Bounds> = targets.iter().map(|t| t.bounds).collect::<Option<_>>()?;
    let same = |which: Across| {
        kept.iter()
            .zip(&effect_bounds(targets, which))
            .all(|(a, b)| close(a, b))
    };
    if same(Across::Each) {
        Some(Across::Each)
    } else if same(Across::Together) {
        Some(Across::Together)
    } else {
        kept.iter()
            .all(|b| close(b, &kept[0]))
            .then(|| Across::Within(kept[0]))
    }
}

/// A length in design units, as a field in the current unit.
fn length(
    ui: &mut egui::Ui,
    units: &mut f64,
    range_mm: std::ops::RangeInclusive<f64>,
) -> egui::Response {
    let mut mm = *units / 10.0;
    let r = ui.add(crate::units::drag_mm(&mut mm, range_mm, 0.05));
    if r.changed() {
        *units = mm * 10.0;
    }
    r
}

fn percent(ui: &mut egui::Ui, v: &mut f64, range: std::ops::RangeInclusive<f64>) -> egui::Response {
    ui.add(
        egui::DragValue::new(v)
            .speed(0.5)
            .range(range)
            .max_decimals(1)
            .suffix(" %"),
    )
}

fn degrees(ui: &mut egui::Ui, v: &mut f64, range: std::ops::RangeInclusive<f64>) -> egui::Response {
    ui.add(
        egui::DragValue::new(v)
            .speed(1.0)
            .range(range)
            .max_decimals(1)
            .suffix("°"),
    )
}

/// A size that's a share of the bounds or a length: its field, and which.
/// Going from one to the other keeps what's drawn (`of` is what the
/// percentage is of, design units).
fn size(ui: &mut egui::Ui, id: &str, v: &mut f64, relative: &mut bool, of: f64, label: egui::Id) {
    if *relative {
        percent(ui, v, 0.0..=100.0).labelled_by(label);
    } else {
        length(ui, v, 0.0..=100.0).labelled_by(label);
    }
    let was = *relative;
    crate::theme::segmented(
        ui,
        id,
        relative,
        &[(true, tr("Relative")), (false, tr("Absolute"))],
    );
    if *relative != was && of > 0.0 {
        let to = if *relative {
            *v / of * 100.0
        } else {
            *v / 100.0 * of
        };
        *v = (to * 100.0).round() / 100.0;
    }
}

fn points_kind(ui: &mut egui::Ui, id: &str, smooth: &mut bool) {
    crate::theme::segmented(
        ui,
        id,
        smooth,
        &[(true, tr("Smooth")), (false, tr("Corner"))],
    );
}

/// Another arrangement of what's drawn at random.
fn shuffle(ui: &mut egui::Ui, seed: &mut u64) {
    if ui
        .button(tr("Shuffle"))
        .on_hover_text(tr("Another random arrangement"))
        .clicked()
    {
        *seed = seed.wrapping_add(7919) % 1_000_000;
    }
}

/// Free Distort's pad: the bounds as a box with a handle on each corner
/// to drag, and a grid across it that shows where the inside goes.
fn corner_pad(ui: &mut egui::Ui, corners: &mut [P; 4], b: Bounds, grabbed: &mut Option<usize>) {
    let p = crate::theme::pal_ui(ui);
    let (pad, resp) =
        ui.allocate_exact_size(Vec2::new(dialog::MIN_W, 220.0), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tr("Corners")));
    // The box, in the bounds' proportions, with room round it to drag into.
    let (w, h) = (b.width().max(1e-6) as f32, b.height().max(1e-6) as f32);
    let room = pad.size() * 0.56;
    let k = (room.x / w).min(room.y / h);
    let frame = Rect::from_center_size(
        pad.center(),
        Vec2::new((w * k).max(24.0), (h * k).max(24.0)),
    );
    let to_pad =
        |q: P| frame.min + Vec2::new(q.x as f32 * frame.width(), q.y as f32 * frame.height());
    let from_pad = |at: Pos2| {
        let at = pad.shrink(6.0).clamp(at);
        P::new(
            ((at.x - frame.min.x) / frame.width()) as f64,
            ((at.y - frame.min.y) / frame.height()) as f64,
        )
    };
    if resp.drag_started()
        && let Some(at) = resp.interact_pointer_pos()
    {
        *grabbed = (0..4)
            .map(|i| (i, to_pad(corners[i]).distance(at)))
            .filter(|(_, d)| *d < 16.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
    }
    if let (Some(i), Some(at)) = (*grabbed, resp.interact_pointer_pos())
        && resp.dragged()
    {
        let q = from_pad(at);
        corners[i] = P::new(
            (q.x * 1000.0).round() / 1000.0,
            (q.y * 1000.0).round() / 1000.0,
        );
    }
    if resp.drag_stopped() {
        *grabbed = None;
    }
    let painter = ui.painter_at(pad);
    painter.rect_filled(pad, 6.0, p.control);
    painter.rect_stroke(
        frame,
        0.0,
        Stroke::new(1.0, p.tertiary),
        egui::StrokeKind::Middle,
    );
    let at = |u: f64, v: f64| {
        let top = corners[0].lerp(corners[1], u);
        let bottom = corners[3].lerp(corners[2], u);
        to_pad(top.lerp(bottom, v))
    };
    for g in 0..=4 {
        let s = g as f64 / 4.0;
        let edge = g == 0 || g == 4;
        let stroke = Stroke::new(1.0, if edge { p.text } else { p.secondary });
        painter.line_segment([at(s, 0.0), at(s, 1.0)], stroke);
        painter.line_segment([at(0.0, s), at(1.0, s)], stroke);
    }
    for (i, c) in corners.iter().enumerate() {
        let sq = Rect::from_center_size(to_pad(*c), Vec2::splat(9.0));
        painter.rect_filled(
            sq,
            1.0,
            if *grabbed == Some(i) {
                p.accent
            } else {
                p.toolbar
            },
        );
        painter.rect_stroke(
            sq,
            1.0,
            Stroke::new(1.5, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
}

impl DistortDialog {
    /// The effect's settings. `b` is the bounds the first path goes by.
    fn controls(&mut self, ui: &mut egui::Ui, b: Bounds) {
        let mean = (b.width() + b.height()) / 2.0;
        // (Points per centimetre, shown per inch when lengths are in inches.)
        let inches = crate::units::current().mm() > 20.0;
        match &mut self.effect {
            Effect::FreeDistort { corners } => {
                corner_pad(ui, corners, b, &mut self.grabbed);
                ui.horizontal(|ui| {
                    crate::theme::caption(ui, tr("Drag the corners."));
                    if *corners != UNIT_BOX && ui.button(tr("Reset")).clicked() {
                        *corners = UNIT_BOX;
                    }
                });
            }
            Effect::PuckerBloat { amount } => {
                ui.horizontal(|ui| {
                    let p = crate::theme::pal_ui(ui);
                    ui.label(
                        egui::RichText::new(tr("Pucker"))
                            .size(12.0)
                            .color(p.secondary),
                    );
                    ui.add(
                        egui::Slider::new(amount, -200.0..=200.0)
                            .show_value(false)
                            .step_by(1.0),
                    )
                    .on_hover_text(tr(
                        "Left pulls the points out and the sides in; right bulges the sides out",
                    ));
                    ui.label(
                        egui::RichText::new(tr("Bloat"))
                            .size(12.0)
                            .color(p.secondary),
                    );
                    percent(ui, amount, -200.0..=200.0);
                });
            }
            Effect::Roughen {
                size: v,
                relative,
                detail,
                smooth,
                seed,
            } => {
                crate::theme::form(ui, "roughen-form", |f| {
                    f.row(tr("Size"), |ui, l| {
                        size(ui, "roughen-size", v, relative, mean, l)
                    });
                    f.row(tr("Detail"), |ui, l| {
                        let per = if inches { 2.54 } else { 1.0 };
                        let mut shown = *detail * per;
                        let r = ui
                            .add(
                                egui::DragValue::new(&mut shown)
                                    .speed(0.1)
                                    .range(0.0..=distort::MAX_DETAIL * per)
                                    .max_decimals(1)
                                    .suffix(if inches { " /in" } else { " /cm" }),
                            )
                            .labelled_by(l)
                            .on_hover_text(tr("How many points along the path"));
                        if r.changed() {
                            *detail = shown / per;
                        }
                    });
                    f.row(trc("anchors", "Points"), |ui, _| {
                        points_kind(ui, "roughen-points", smooth)
                    });
                });
                shuffle(ui, seed);
            }
            Effect::Transform(t) => {
                crate::theme::form(ui, "transform-effect-form", |f| {
                    f.row(tr("Scale"), |ui, l| {
                        percent(ui, &mut t.scale_h, -1000.0..=1000.0)
                            .labelled_by(l)
                            .on_hover_text(tr("Horizontal"));
                        percent(ui, &mut t.scale_v, -1000.0..=1000.0)
                            .labelled_by(l)
                            .on_hover_text(tr("Vertical"));
                    });
                    f.row(tr("Move"), |ui, l| {
                        length(ui, &mut t.move_h, -500.0..=500.0)
                            .labelled_by(l)
                            .on_hover_text(tr("Horizontal"));
                        length(ui, &mut t.move_v, -500.0..=500.0)
                            .labelled_by(l)
                            .on_hover_text(tr("Vertical"));
                    });
                    f.row(tr("Angle"), |ui, l| {
                        degrees(ui, &mut t.rotate, -360.0..=360.0)
                            .labelled_by(l)
                            .on_hover_text(tr(
                                "A positive angle turns clockwise, as in the Transform panel",
                            ));
                    });
                    f.row(tr("Copies"), |ui, l| {
                        ui.add(
                            egui::DragValue::new(&mut t.copies)
                                .speed(0.1)
                                .range(0..=360),
                        )
                        .labelled_by(l)
                        .on_hover_text(tr(
                            "Each copy is transformed again from the last; they sew as one object",
                        ));
                    });
                    f.row(tr("Reference point"), |ui, _| {
                        let at = ((t.reference % 3) as i8 - 1, (t.reference / 3) as i8 - 1);
                        if let Some((x, y)) = crate::layout::reference_locator(ui, at) {
                            t.reference = ((y + 1) * 3 + (x + 1)) as u8;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut t.reflect_x, tr("Reflect X"));
                    ui.checkbox(&mut t.reflect_y, tr("Reflect Y"));
                    ui.checkbox(&mut t.random, tr("Random"))
                        .on_hover_text(tr("Each object by a random share of these settings"));
                    if t.random {
                        shuffle(ui, &mut t.seed);
                    }
                });
            }
            Effect::Tweak {
                h,
                v,
                relative,
                anchors,
                ins,
                outs,
                seed,
            } => {
                crate::theme::form(ui, "tweak-form", |f| {
                    f.row(tr("Horizontal"), |ui, l| {
                        if *relative {
                            percent(ui, h, 0.0..=100.0).labelled_by(l);
                        } else {
                            length(ui, h, 0.0..=100.0).labelled_by(l);
                        }
                    });
                    f.row(tr("Vertical"), |ui, l| {
                        if *relative {
                            percent(ui, v, 0.0..=100.0).labelled_by(l);
                        } else {
                            length(ui, v, 0.0..=100.0).labelled_by(l);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.add_space(crate::theme::control_indent(ui));
                    let was = *relative;
                    crate::theme::segmented(
                        ui,
                        "tweak-relative",
                        relative,
                        &[(true, tr("Relative")), (false, tr("Absolute"))],
                    );
                    if *relative != was && b.width() > 0.0 && b.height() > 0.0 {
                        let to = |x: f64, of: f64| {
                            let to = if *relative {
                                x / of * 100.0
                            } else {
                                x / 100.0 * of
                            };
                            (to * 100.0).round() / 100.0
                        };
                        (*h, *v) = (to(*h, b.width()), to(*v, b.height()));
                    }
                });
                ui.checkbox(anchors, tr("Anchor points"));
                ui.checkbox(ins, tr("“In” control points"));
                ui.checkbox(outs, tr("“Out” control points"));
                shuffle(ui, seed);
            }
            Effect::Twist { angle } => {
                crate::theme::form(ui, "twist-form", |f| {
                    f.row(tr("Angle"), |ui, l| {
                        degrees(ui, angle, -3600.0..=3600.0)
                            .labelled_by(l)
                            .on_hover_text(tr("A positive angle twists clockwise: most in the middle, not at all at the corners"));
                    });
                });
            }
            Effect::ZigZag {
                size: v,
                relative,
                ridges,
                smooth,
            } => {
                crate::theme::form(ui, "zig-zag-form", |f| {
                    f.row(tr("Size"), |ui, l| {
                        size(ui, "zig-zag-size", v, relative, mean, l)
                    });
                    f.row(tr("Ridges"), |ui, l| {
                        ui.add(
                            egui::DragValue::new(ridges)
                                .speed(0.1)
                                .range(0..=distort::MAX_RIDGES),
                        )
                        .labelled_by(l)
                        .on_hover_text(tr("How many on each segment of the path"));
                    });
                    f.row(trc("anchors", "Points"), |ui, _| {
                        points_kind(ui, "zig-zag-points", smooth)
                    });
                });
            }
        }
    }
}

impl Studio {
    /// Open Object › Distort & Transform › `kind` for the selection: with
    /// the settings its paths have, when they have that effect.
    pub fn open_distort_dialog(&mut self, kind: Kind) {
        let indices = self.sel_indices();
        if indices.is_empty() {
            return;
        }
        let targets = self.ed.doc.effect_targets(&indices);
        if targets.is_empty() {
            self.ws.status = tr("Distort & Transform works on shapes: turn text into outlines first (Type › Create Outlines).").to_string();
            return;
        }
        let first = targets
            .iter()
            .find_map(|t| t.effect.filter(|e| e.kind() == kind));
        let all_have = targets
            .iter()
            .all(|t| t.effect.is_some_and(|e| e.kind() == kind));
        let effect = first.unwrap_or_else(|| kind.default_effect());
        // Paths in one group distort as the one shape they make.
        let group = |t: &EffectTarget| self.ed.doc.shapes[t.index].groups.first();
        let grouped = targets.len() > 1
            && group(&targets[0]).is_some()
            && targets.iter().all(|t| group(t) == group(&targets[0]));
        let kept = all_have.then(|| kept_across(&targets)).flatten();
        let across = kept.unwrap_or(if grouped {
            Across::Together
        } else {
            Across::Each
        });
        let untouched = kept.is_some()
            && targets
                .iter()
                .enumerate()
                .all(|(k, t)| t.effect == Some(effect.for_object(k)));
        let opened = untouched.then_some((effect, across));
        let points = targets
            .iter()
            .filter_map(|t| self.ed.doc.edit_path(t.index).ok())
            .map(|p| distort::anchor_count(&p))
            .sum();
        self.layout.distort_dialog = Some(DistortDialog {
            effect,
            across,
            base: self.ed.doc.clone(),
            indices,
            had: targets.iter().filter(|t| t.effect.is_some()).count(),
            replaces: targets
                .iter()
                .filter_map(|t| t.effect)
                .map(|e| e.kind())
                .find(|k| *k != kind),
            targets,
            shown: opened,
            opened,
            points,
            grabbed: None,
        });
    }

    /// Object › Distort & Transform › Remove Effect: the selection's paths
    /// as they were before theirs.
    pub fn remove_effect_selected(&mut self) {
        let indices = self.sel_indices();
        let had = self.ed.doc.has_effects()
            && self
                .ed.doc
                .effect_targets(&indices)
                .iter()
                .any(|t| t.effect.is_some());
        if !had {
            self.ws.status = tr("Nothing selected has an effect to remove.").to_string();
            return;
        }
        let uids: Vec<usize> = indices
            .iter()
            .filter_map(|&i| self.ed.doc.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        match self.structural(|doc| doc.remove_effect(&indices).map(|_| ())) {
            Ok(()) => self.ws.status = tr("Effect removed.").to_string(),
            Err(e) => self.ws.status = tr!("Couldn't distort: {error}", error = format!("{e:#}")),
        }
        self.restore_selection(&uids);
        self.ed.dirty = true;
    }

    /// Cancel the window (Escape), putting the document back.
    pub fn cancel_distort_dialog(&mut self) {
        if let Some(d) = self.layout.distort_dialog.take() {
            self.ed.doc = d.base;
            self.ed.dirty = true;
        }
    }

    /// The open Distort & Transform window, previewing on the canvas.
    pub fn distort_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.layout.distort_dialog.take() else {
            return;
        };
        let kind = d.effect.kind();
        let (mut ok, mut cancel, mut remove) = (false, false, false);
        let first = effect_bounds(&d.targets, d.across)
            .first()
            .copied()
            .unwrap_or_else(Bounds::empty);
        // Modal, like the other windows that preview into the document:
        // nothing else may edit it until OK or Cancel. The tall ones sit
        // beside the design rather than over it.
        let place = match kind {
            Kind::FreeDistort | Kind::Transform | Kind::Tweak => dialog::Place::TopLeft,
            _ => dialog::Place::Top,
        };
        dialog::show(ctx, egui::Id::unique("distort"), place, |ui| {
            dialog::heading(ui, tr(label(kind)));
            d.controls(ui, first);
            if d.targets.len() > 1 {
                let mut together = d.across != Across::Each;
                if ui
                    .checkbox(&mut together, tr("Distort together"))
                    .on_hover_text(tr("As one shape, by the bounds of the whole selection, rather than each by its own"))
                    .changed()
                {
                    d.across = if together { Across::Together } else { Across::Each };
                }
            }
            let mut note = trn!("{n} point.", "{n} points.", n = d.points);
            if let Some(other) = d.replaces {
                note.push(' ');
                note.push_str(&tr!(
                    "Takes the place of {effect}.",
                    effect = tr(label(other))
                ));
            }
            crate::theme::caption(ui, note);
            dialog::buttons(ui, |ui| {
                ok = dialog::primary(ui, tr("OK"), true).clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter));
                cancel = dialog::secondary(ui, tr("Cancel")).clicked()
                    || ui.input(|i| i.key_pressed(Key::Escape));
                if d.had > 0 {
                    dialog::apart(ui, |ui| {
                        remove = dialog::secondary(ui, tr("Remove Effect")).clicked();
                    });
                }
            });
        });
        // Preview: the effect on the outlines as they were, into the shapes.
        if d.shown != Some((d.effect, d.across)) {
            let boxes = effect_bounds(&d.targets, d.across);
            d.points = 0;
            for (k, (t, b)) in d.targets.iter().zip(&boxes).enumerate() {
                let path = d.effect.for_object(k).apply(&t.base, *b, MAX_ANCHORS);
                d.points += distort::anchor_count(&path);
                self.ed.doc.preview_path(t.index, &path);
            }
            self.ed.dirty = true;
            d.shown = Some((d.effect, d.across));
        }
        if !(ok || cancel || remove) {
            self.layout.distort_dialog = Some(d);
            return;
        }
        let uids: Vec<usize> = d
            .indices
            .iter()
            .filter_map(|&i| d.base.shapes.get(i))
            .map(|s| s.uid)
            .collect();
        self.ed.doc = d.base;
        // (As it opened, or an effect that changes nothing where there was
        // none: no undo step.)
        let nothing =
            d.opened == Some((d.effect, d.across)) || (d.effect.is_identity() && d.had == 0);
        if remove || (ok && !nothing) {
            let (effect, across, indices) = (d.effect, d.across, d.indices);
            let mut n = 0;
            let done = self.structural(|doc| {
                n = if remove {
                    doc.remove_effect(&indices)?
                } else {
                    doc.set_effect(&indices, &effect, across)?
                };
                Ok(())
            });
            self.ws.status = match done {
                Err(e) => tr!("Couldn't distort: {error}", error = format!("{e:#}")),
                Ok(()) if remove || effect.is_identity() => tr("Effect removed.").to_string(),
                Ok(()) => trn!(
                    "{effect} on {n} path.",
                    "{effect} on {n} paths.",
                    n = n,
                    effect = tr(label(kind))
                ),
            };
        }
        self.restore_selection(&uids);
        self.ed.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Action;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use zigzag::bezier::BezPath;

    const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
  <path id="sq" d="M20 20L60 20L60 60L20 60Z" fill="#c00"/>
  <rect id="box" x="70" y="20" width="20" height="20" fill="#06c"/>
  <path id="line" d="M10 80 L90 80" stroke="#000" fill="none" stroke-width="0.4"/>
</svg>"##;

    fn studio() -> Harness<'static, Studio> {
        // (A file of its own per test: they run at once.)
        static NTH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nth = NTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tl-distort-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("art-{nth}.svg"));
        std::fs::write(&file, ART).unwrap();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1000.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(Some(file), None),
            );
        h.run_steps(4);
        h
    }

    fn find(h: &Harness<'_, Studio>, id: &str) -> usize {
        let tagged = format!("{id}_");
        let shapes = &h.state().ed.doc.shapes;
        shapes
            .iter()
            .position(|s| s.id == id || s.id.starts_with(&tagged))
            .unwrap()
    }

    fn path(h: &Harness<'_, Studio>, id: &str) -> BezPath {
        h.state().ed.doc.edit_path(find(h, id)).unwrap()
    }

    fn count(h: &Harness<'_, Studio>, id: &str) -> usize {
        distort::anchor_count(&path(h, id))
    }

    /// Points of the shape as the canvas draws it.
    fn drawn(h: &Harness<'_, Studio>, id: &str) -> usize {
        match &h.state().ed.doc.shapes[find(h, id)].geometry {
            zigzag::svg::Geometry::Fill { rings, .. } => rings.iter().map(Vec::len).sum(),
            zigzag::svg::Geometry::Stroke { lines, .. } => lines.iter().map(|l| l.0.len()).sum(),
        }
    }

    fn open(h: &mut Harness<'_, Studio>, ids: &[&str], kind: Kind) {
        let sel: Vec<usize> = ids.iter().map(|id| find(h, id)).collect();
        h.state_mut().set_selection(&sel);
        h.state_mut().run_action(Action::Distort(kind));
        h.run_steps(3);
    }

    fn dialog<'a>(h: &'a mut Harness<'_, Studio>) -> &'a mut DistortDialog {
        h.state_mut().layout.distort_dialog.as_mut().unwrap()
    }

    #[test]
    fn the_menu_has_the_seven_effects() {
        let menus = crate::commands::menus();
        let object = &menus
            .iter()
            .find(|(title, _)| *title == "Object")
            .unwrap()
            .1;
        let sub = object
            .iter()
            .find_map(|e| match e {
                crate::commands::Entry::Sub(title, items) if *title == "Distort & Transform" => {
                    Some(items)
                }
                _ => None,
            })
            .unwrap();
        let labels: Vec<&str> = sub
            .iter()
            .filter_map(|e| match e {
                crate::commands::Entry::Item(_, label, _) => Some(*label),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Free Distort…",
                "Pucker & Bloat…",
                "Roughen…",
                "Transform…",
                "Tweak…",
                "Twist…",
                "Zig Zag…",
                "Remove Effect"
            ]
        );
    }

    #[test]
    fn zig_zag_previews_and_escape_puts_it_back() {
        let mut h = studio();
        let before = drawn(&h, "sq");
        let undo = h.state().ed.undo.len();
        let sq = find(&h, "sq");
        h.state_mut().set_selection(&[sq]);
        h.run_steps(2);
        let box_before = h.state().selection_bounds();
        assert_eq!(h.state().corner_widgets().len(), 4);
        open(&mut h, &["sq"], Kind::ZigZag);
        h.get_by_label("Ridges");
        assert!(h.state().previewing());
        assert!(drawn(&h, "sq") > before, "the preview is on the canvas");
        // The selection's box is the preview's (ridges 1 mm out all round);
        // its corner widgets, which are the file's outline's, are put away.
        let shown = h.state().selection_bounds();
        assert!(shown.width() > box_before.width() + 15.0, "{shown:?}");
        assert!(h.state().corner_widgets().is_empty());
        // The file is as it was until OK.
        assert!(!h.state().ed.doc.has_effects());
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().layout.distort_dialog.is_none());
        assert_eq!(drawn(&h, "sq"), before);
        assert_eq!(h.state().selection_bounds().width(), box_before.width());
        assert_eq!(h.state().corner_widgets().len(), 4);
        assert_eq!(h.state().ed.undo.len(), undo);
        assert!(!h.state().ed.modified);
    }

    #[test]
    fn ok_keeps_the_effect_live_and_the_window_opens_on_it_again() {
        let mut h = studio();
        let undo = h.state().ed.undo.len();
        open(&mut h, &["sq"], Kind::ZigZag);
        if let Effect::ZigZag { ridges, smooth, .. } = &mut dialog(&mut h).effect {
            (*ridges, *smooth) = (2, false);
        }
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.state().layout.distort_dialog.is_none());
        assert_eq!(h.state().ed.undo.len(), undo + 1, "{}", h.state().ws.status);
        assert_eq!(count(&h, "sq"), 12);
        let want = Effect::ZigZag {
            size: 10.0,
            relative: false,
            ridges: 2,
            smooth: false,
        };
        assert_eq!(h.state().ed.doc.live_effect(find(&h, "sq")), Some(want));
        assert_eq!(
            h.state().sel_indices(),
            vec![find(&h, "sq")],
            "still selected"
        );
        // Again: its settings, and OK with nothing changed is no edit.
        open(&mut h, &["sq"], Kind::ZigZag);
        assert_eq!(dialog(&mut h).effect, want);
        h.get_by_label("Remove Effect");
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.undo.len(), undo + 1);
        // Changed: ridges of the square, not of the ridges.
        open(&mut h, &["sq"], Kind::ZigZag);
        if let Effect::ZigZag { ridges, .. } = &mut dialog(&mut h).effect {
            *ridges = 4;
        }
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(count(&h, "sq"), 20);
        assert_eq!(h.state().ed.undo.len(), undo + 2);
        // Undo: the two ridges again, still live.
        h.state_mut().run_action(Action::Undo);
        h.run_steps(2);
        assert_eq!(count(&h, "sq"), 12);
        assert_eq!(h.state().ed.doc.live_effect(find(&h, "sq")), Some(want));
    }

    #[test]
    fn another_effect_takes_its_place_and_remove_gives_the_path_back() {
        let mut h = studio();
        open(&mut h, &["sq"], Kind::Twist);
        dialog(&mut h).effect = Effect::Twist { angle: 45.0 };
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(count(&h, "sq") > 4);
        open(&mut h, &["sq"], Kind::PuckerBloat);
        h.get_by_label_contains("Takes the place of Twist.");
        dialog(&mut h).effect = Effect::PuckerBloat { amount: 40.0 };
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(count(&h, "sq"), 4);
        assert_eq!(
            h.state().ed.doc.live_effect(find(&h, "sq")),
            Some(Effect::PuckerBloat { amount: 40.0 })
        );
        // The window's Remove Effect.
        open(&mut h, &["sq"], Kind::PuckerBloat);
        h.get_by_label("Remove Effect").click();
        h.run_steps(3);
        assert!(h.state().layout.distort_dialog.is_none());
        assert!(!h.state().ed.doc.has_effects());
        assert!(path(&h, "sq")[0].anchors.iter().all(|a| !a.has_handles()));
        // And the menu's.
        open(&mut h, &["sq"], Kind::Twist);
        dialog(&mut h).effect = Effect::Twist { angle: 45.0 };
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.state().ed.doc.has_effects());
        h.state_mut().run_action(Action::RemoveEffect);
        h.run_steps(2);
        assert!(!h.state().ed.doc.has_effects());
        assert_eq!(count(&h, "sq"), 4);
        // With none to take off, it says so and makes no undo step.
        let undo = h.state().ed.undo.len();
        h.state_mut().run_action(Action::RemoveEffect);
        assert_eq!(h.state().ed.undo.len(), undo);
    }

    #[test]
    fn several_paths_can_distort_together_and_a_rectangle_takes_one() {
        let mut h = studio();
        open(&mut h, &["sq", "box"], Kind::Twist);
        h.get_by_label("Distort together");
        assert_eq!(dialog(&mut h).across, Across::Each);
        dialog(&mut h).effect = Effect::Twist { angle: 90.0 };
        dialog(&mut h).across = Across::Together;
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(h.state().ws.status, "Twist on 2 paths.");
        for id in ["sq", "box"] {
            assert_eq!(
                h.state().ed.doc.live_effect(find(&h, id)),
                Some(Effect::Twist { angle: 90.0 })
            );
        }
        // Open on the pair again: together still, nothing to change.
        let undo = h.state().ed.undo.len();
        open(&mut h, &["sq", "box"], Kind::Twist);
        assert_eq!(dialog(&mut h).across, Across::Together);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.undo.len(), undo);
        // And on one of the pair: it keeps the pair's bounds.
        open(&mut h, &["box"], Kind::Twist);
        assert!(matches!(dialog(&mut h).across, Across::Within(_)));
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.undo.len(), undo);
    }

    #[test]
    fn an_open_line_takes_a_zig_zag_and_roughen_can_be_shuffled() {
        let mut h = studio();
        open(&mut h, &["line"], Kind::ZigZag);
        h.get_by_label("OK").click();
        h.run_steps(3);
        let p = path(&h, "line");
        assert_eq!(p[0].anchors.len(), 6);
        assert!(!p[0].closed);
        open(&mut h, &["sq"], Kind::Roughen);
        let before = dialog(&mut h).effect;
        let shown = h.state().ed.doc.shapes[find(&h, "sq")].geometry.clone();
        h.get_by_label("Shuffle").click();
        h.run_steps(3);
        assert_ne!(dialog(&mut h).effect, before);
        let now = &h.state().ed.doc.shapes[find(&h, "sq")].geometry;
        assert!(
            format!("{now:?}") != format!("{shown:?}"),
            "another roughening on the canvas"
        );
        h.key_press(Key::Escape);
        h.run_steps(3);
    }

    #[test]
    fn free_distort_corners_drag_in_the_pad() {
        let mut h = studio();
        open(&mut h, &["sq"], Kind::FreeDistort);
        let pad = h.get_by_label("Corners").rect();
        // The square's box is in the middle of the pad: its top right corner.
        let side = (pad.size() * 0.56).min_elem();
        let corner = pad.center() + Vec2::new(side / 2.0, -side / 2.0);
        let to = corner + Vec2::new(30.0, -20.0);
        h.hover_at(corner);
        h.run_steps(1);
        h.drag_at(corner);
        h.run_steps(1);
        for k in 1..=4 {
            h.hover_at(corner + (to - corner) * (k as f32 / 4.0));
            h.run_steps(1);
        }
        h.drop_at(to);
        h.run_steps(3);
        let Effect::FreeDistort { corners } = dialog(&mut h).effect else {
            panic!("free distort");
        };
        assert!(corners[1].x > 1.1 && corners[1].y < -0.05, "{corners:?}");
        assert_eq!(corners[0], UNIT_BOX[0]);
        h.get_by_label("Reset").click();
        h.run_steps(2);
        assert_eq!(
            dialog(&mut h).effect,
            Effect::FreeDistort { corners: UNIT_BOX }
        );
        h.key_press(Key::Escape);
        h.run_steps(3);
    }

    #[test]
    fn every_window_opens_and_applies() {
        for kind in Kind::ALL {
            let mut h = studio();
            open(&mut h, &["sq", "box", "line"], kind);
            h.get_by_label(label(kind));
            let d = dialog(&mut h);
            d.effect = match d.effect {
                Effect::FreeDistort { mut corners } => {
                    corners[2] = P::new(1.2, 1.1);
                    Effect::FreeDistort { corners }
                }
                Effect::PuckerBloat { .. } => Effect::PuckerBloat { amount: -30.0 },
                Effect::Twist { .. } => Effect::Twist { angle: 30.0 },
                Effect::Transform(t) => Effect::Transform(distort::Transform {
                    rotate: 15.0,
                    copies: 2,
                    ..t
                }),
                e => e,
            };
            h.run_steps(2);
            h.get_by_label("OK").click();
            h.run_steps(3);
            assert!(h.state().layout.distort_dialog.is_none(), "{kind:?}");
            assert!(
                h.state().ws.status.contains("3 paths"),
                "{kind:?}: {}",
                h.state().ws.status
            );
            for id in ["sq", "box", "line"] {
                let e = h.state().ed.doc.live_effect(find(&h, id));
                assert_eq!(e.map(|e| e.kind()), Some(kind), "{id}");
            }
        }
    }
}
