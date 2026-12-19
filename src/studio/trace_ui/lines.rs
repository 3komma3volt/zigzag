//! Line drawing controls adapted from MJLHThomassen's PR #115.
use super::*;
use zigzag::trace::LineMethod;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Settings {
    pub method: Option<LineMethod>,
    blur: Option<f64>,
    ratio: Option<f64>,
    threshold: Option<f64>,
    sharpness: Option<f64>,
    low: Option<f64>,
}

impl Settings {
    pub fn finder(&self, detail: f64) -> Option<LineFinder> {
        let auto = LineFinder::new(self.method?, detail);
        Some(LineFinder {
            blur: self.blur.unwrap_or(auto.blur),
            ratio: self.ratio.unwrap_or(auto.ratio),
            threshold: self.threshold.unwrap_or(auto.threshold),
            sharpness: self.sharpness.unwrap_or(auto.sharpness),
            low: self.low.unwrap_or(auto.low),
            ..auto
        })
    }

    pub fn method_row(&mut self, f: &mut theme::Form) {
        f.row(tr("Method"), |ui, l| {
            let mut method = self.method;
            egui::ComboBox::from_id_salt("line-method")
                .width(ui.available_width())
                .truncate()
                .selected_text(
                    method
                        .map(line_method)
                        .unwrap_or_else(|| tr("Threshold").into()),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut method, None, tr("Threshold"));
                    for m in LineMethod::ALL {
                        ui.selectable_value(&mut method, Some(m), line_method(m))
                            .on_hover_text(line_method_about(m));
                    }
                })
                .response
                .labelled_by(l);
            if method != self.method {
                *self = Self {
                    method,
                    ..Default::default()
                };
            }
        });
    }

    pub fn advanced(&mut self, ui: &mut egui::Ui, detail: f64) {
        let Some(method) = self.method else { return };
        let auto = LineFinder::new(method, detail);
        ui.add_space(space::S);
        egui::CollapsingHeader::new(tr("Advanced")).id_salt("trace-line-advanced").default_open(false).show(ui, |ui| {
            theme::form_for(ui, "lines-advanced-form", true, |f| {
                f.row(tr("Blur"), |ui, l| {
                    auto_bar(ui, l, &mut self.blur, auto.blur, 0.3..=8.0, PX, 1)
                        .on_hover_text(tr("How much the picture is blurred first: less finds finer lines. (Pixels in a picture 600 pixels across.)"));
                });
                if method != LineMethod::Canny {
                    f.row(tr("Blur ratio"), |ui, l| {
                        auto_bar(ui, l, &mut self.ratio, auto.ratio, 1.1..=5.0, "×", 1)
                            .on_hover_text(tr("How many times as much the second blur is: more makes wider lines."));
                    });
                }
                f.row(tr("Threshold"), |ui, l| {
                    let (range, about) = match method {
                        LineMethod::Dog => (0.5..=30.0, tr("How much darker an edge's side must be to be drawn: less draws fainter edges.")),
                        LineMethod::Xdog => (5.0..=95.0, tr("How dark a part must come out to be drawn: less fills in more.")),
                        LineMethod::Canny => (5.0..=150.0, tr("How strong an edge must be to start a line: less draws fainter edges.")),
                    };
                    auto_bar(ui, l, &mut self.threshold, auto.threshold, range, "", 1).on_hover_text(about);
                });
                if method == LineMethod::Xdog {
                    f.row(tr("Sharpness"), |ui, l| {
                        auto_bar(ui, l, &mut self.sharpness, auto.sharpness, 0.0..=100.0, "", 0)
                            .on_hover_text(tr("How much the edges are sharpened: more makes bolder lines."));
                    });
                }
                if method == LineMethod::Canny {
                    f.row(tr("Weak edges"), |ui, l| {
                        auto_bar(ui, l, &mut self.low, auto.low, 0.0..=100.0, "%", 0)
                            .on_hover_text(tr("How strong, as a share of Threshold, an edge must be to carry on a line: less joins up more."));
                    });
                }
            });
        });
    }
}
/// A line method's name, its look first.
fn line_method(m: LineMethod) -> String {
    match m {
        LineMethod::Dog => tr("Sketch - (DoG)"),
        LineMethod::Xdog => tr("Ink - (XDoG)"),
        LineMethod::Canny => tr("Outlines - (Canny)"),
    }
    .to_string()
}

/// What a line method draws, for its tooltip.
fn line_method_about(m: LineMethod) -> String {
    match m {
        LineMethod::Dog => tr("Soft lines along light and dark, like a pencil sketch."),
        LineMethod::Xdog => {
            tr("Bold lines, with the darkest parts filled in, like an ink drawing.")
        }
        LineMethod::Canny => {
            tr("One clean line along each edge, with few specks. Suits a running stitch.")
        }
    }
    .to_string()
}
/// Room for the value and unit without moving the slider.
const VALUE_W: f32 = 48.0;

/// Keep the numeric field on the same row even after a long label.
fn bar_width(ui: &mut egui::Ui) {
    let room = ui.available_width() - VALUE_W - ui.spacing().item_spacing.x;
    ui.spacing_mut().slider_width = room.clamp(40.0, 100.0);
}

/// A bar's value, to read or type: [`VALUE_W`] wide.
fn value(ui: &mut egui::Ui, field: egui::DragValue) -> egui::Response {
    ui.add_sized(Vec2::new(VALUE_W, ui.spacing().interact_size.y), field)
}
/// Pixels' unit, after a value (not translated, as in every field).
const PX: &str = " px";

/// A setting follows Detail until edited, or again once it's put back where
/// that has it (see [`theme::slider_home`]) or after Reset to Defaults.
fn auto_bar(
    ui: &mut egui::Ui,
    l: egui::Id,
    v: &mut Option<f64>,
    auto: f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
    decimals: usize,
) -> egui::Response {
    let mut x = v.unwrap_or(auto);
    bar_width(ui);
    let step = if decimals == 0 { 1.0 } else { 0.1 };
    let (r, back) = theme::slider_home(ui, &mut x, false, range.clone(), step, auto);
    let r = r.labelled_by(l) | value(
        ui,
        egui::DragValue::new(&mut x)
            .range(range)
            .speed(step)
            .fixed_decimals(decimals)
            .suffix(suffix),
    )
    .labelled_by(l);
    if back {
        *v = None;
    } else if r.changed() {
        *v = Some(x);
    }
    r
}

#[cfg(test)]
mod home_tests {
    use super::*;

    /// An advanced setting put back where Detail has it follows Detail
    /// again, not stays at what that was.
    #[test]
    fn a_double_click_has_a_line_setting_follow_detail_again() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder()
            .with_size(Vec2::new(320., 80.))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
            |ui, v: &mut Option<f64>| {
                let l = ui.label("Blur").id;
                auto_bar(ui, l, v, 2.0, 0.3..=8.0, PX, 1);
            },
            Some(5.0),
        );
        h.run_steps(3);
        let at = h.get_by_role(egui::accesskit::Role::Slider).rect().center();
        h.hover_at(at);
        h.run_steps(1);
        for pressed in [true, false, true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
            h.run_steps(1);
        }
        h.run_steps(2);
        assert_eq!(*h.state(), None);
    }
}
