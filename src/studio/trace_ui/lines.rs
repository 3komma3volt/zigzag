//! Line drawing controls adapted from MJLHThomassen's PR #115.
use super::*;
use crate::icons::Icon;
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
/// Keep the reset button still as the value changes.
const VALUE_W: f32 = 48.0;

/// A bar in a row with its value ([`VALUE_W`]) and reset after it:
/// shorter by the reset and by what the value's wider than a field is, so
/// the row's as wide as a bar and its value were (the Angle's), which fit
/// the options' column in every language.
fn bar_width(ui: &mut egui::Ui) {
    let gap = ui.spacing().item_spacing.x;
    let wider = (VALUE_W - ui.spacing().interact_size.x).max(0.0);
    // (And no wider than the row has room for, after a long label.)
    let room = ui.available_width() - VALUE_W - 18.0 - 2.0 * gap;
    let w = (ui.spacing().slider_width - (18.0 + gap + wider))
        .min(room)
        .max(40.0);
    ui.spacing_mut().slider_width = w;
}

/// A bar's value, to read or type: [`VALUE_W`] wide.
fn value(ui: &mut egui::Ui, field: egui::DragValue) -> egui::Response {
    ui.add_sized(Vec2::new(VALUE_W, ui.spacing().interact_size.y), field)
}
/// Pixels' unit, after a value (not translated, as in every field).
const PX: &str = " px";

/// A slider for a setting that follows `auto` until it's changed (`Some`);
/// its reset puts it back to following.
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
    let r = ui
        .add(
            egui::Slider::new(&mut x, range.clone())
                .show_value(false)
                .step_by(step),
        )
        .labelled_by(l);
    let r = r | value(
        ui,
        egui::DragValue::new(&mut x)
            .range(range)
            .speed(step)
            .fixed_decimals(decimals)
            .suffix(suffix),
    )
    .labelled_by(l);
    if r.changed() {
        *v = Some(x);
    }
    let rr = ui
        .add_enabled_ui(v.is_some(), |ui| {
            theme::icon_button(ui, Icon::Refresh, tr("Reset"), false, 18.0)
        })
        .inner;
    if rr.on_hover_text(tr("Back to what Detail sets")).clicked() {
        *v = None;
    }
    r
}
