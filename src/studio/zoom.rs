//! Zoom that counts from the design's real size: 100% (View › Actual
//! Size) shows a millimetre of the design as a millimetre of the screen,
//! as Wilcom's and Hatch's Zoom 1:1 and Illustrator's (and VectorCraft's)
//! Actual Size with Display Print Size on do.
//!
//! The screen's size is what the system says of the display the window
//! is on (VectorCraft's `screen_density.rs` does the same):
//!
//! - macOS: `CGDisplayScreenSize` against the display's size in points.
//! - Windows: the monitor's raw density (`GetDpiForMonitor`).
//! - Elsewhere, or a display that says nothing believable: 96 of the
//!   system's points to an inch, as Windows counts at 100%.
//!
//! The keys 1, 2 and 3 are zooms to come back to while digitizing: 1 is
//! the real size, 2 and 3 the two zooms set in Settings › General (300%
//! and 600% to start with). A key takes the view there, about the
//! pointer; the same key again goes back to where the view was.

use crate::app::Studio;
use crate::canvas::View;
use eframe::egui::{self, Pos2};
use zigzag::i18n::tr;

/// An inch, in millimetres.
const MM_PER_INCH: f32 = 25.4;

/// What's assumed of a display that doesn't say how large it is: the
/// system's points to a millimetre (96 an inch).
const FALLBACK_POINTS_PER_MM: f32 = 96.0 / MM_PER_INCH;

/// How often the display is looked at again, in seconds (the window may
/// have moved to another one).
const LOOK_EVERY: f64 = 1.0;

/// The zooms the status bar offers, in percent.
pub const STOPS: [f32; 9] = [25.0, 50.0, 100.0, 150.0, 200.0, 300.0, 400.0, 600.0, 800.0];

/// The zooms the keys 2 and 3 start with, in percent.
pub const FIRST_KEYS: [u32; 2] = [300, 600];

/// The zooms a key may be set to, in percent.
pub const KEY_RANGE: std::ops::RangeInclusive<u32> = 25..=2000;

#[derive(Default)]
pub struct Zoom {
    /// The display's device pixels to a millimetre, as last measured:
    /// `None` when it doesn't say (the fallback is used).
    device_per_mm: Option<f32>,
    /// The system's device pixels to a point there.
    native: f32,
    /// The window's pixels to a point (with the interface size).
    ppp: f32,
    /// When the display was last looked at.
    looked: Option<f64>,
    /// Where the pointer is, as of this frame: what a zoom key zooms
    /// about.
    pointer: Option<Pos2>,
    /// Where the view was before a zoom key took it elsewhere, and the
    /// zoom that key went to: the same key again goes back.
    back: Option<(View, f32)>,
    /// The zoom being typed in the status bar, while it's being typed.
    pub(crate) typed: Option<String>,
}

impl Zoom {
    /// The window's points to a millimetre of the screen.
    fn points_per_mm(&self) -> f32 {
        let ppp = if self.ppp > 0.0 { self.ppp } else { 1.0 };
        let native = if self.native > 0.0 { self.native } else { ppp };
        match self.device_per_mm {
            Some(d) => d / ppp,
            None => FALLBACK_POINTS_PER_MM * native / ppp,
        }
    }
}

impl Studio {
    /// Look at the display the window is on (once a second): how large
    /// it is, so 100% can be the design's real size.
    pub(crate) fn measure_screen(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.zoom.ppp = ctx.pixels_per_point();
        self.zoom.pointer = ctx.pointer_hover_pos();
        // (A test is on no display: the one the tests run beside isn't
        // theirs to measure.)
        if cfg!(test) {
            return;
        }
        if self.zoom.looked.is_some_and(|t| now - t < LOOK_EVERY) {
            return;
        }
        self.zoom.looked = Some(now);
        let (native, outer) = ctx.input(|i| (i.viewport().native_pixels_per_point, i.viewport().outer_rect));
        let native = native.unwrap_or(1.0);
        self.zoom.native = native;
        // (The window's middle in the system's points: egui's are scaled
        // by the interface size.)
        let at = outer.map(|r| r.center().to_vec2() * ctx.zoom_factor());
        self.zoom.device_per_mm = display_pixels_per_mm(at.map(|v| (v.x as f64, v.y as f64)), native);
    }

    /// Whether the display said how large it is (100% is a guess when it
    /// didn't).
    pub(crate) fn screen_measured(&self) -> bool {
        self.zoom.device_per_mm.is_some()
    }

    /// The view's zoom in percent: 100 is the design's real size.
    pub(crate) fn zoom_percent(&self) -> f32 {
        self.ws.view.scale / self.zoom.points_per_mm() * 100.0
    }

    /// Zoom to `percent` of the real size, keeping the design point under
    /// `anchor` (the canvas's middle when it's `None`) where it is.
    pub(crate) fn zoom_to_percent(&mut self, percent: f32, anchor: Option<Pos2>) {
        let rect = self.ws.canvas_rect;
        if rect.width() <= 0.0 || !percent.is_finite() || percent <= 0.0 {
            return;
        }
        let want = self.zoom.points_per_mm() * percent / 100.0;
        let at = anchor.filter(|p| rect.contains(*p)).unwrap_or(rect.center());
        self.ws.view.zoom_at(rect, at, want / self.ws.view.scale);
    }

    /// A zoom key (1, 2, 3, or View › Actual Size): to `percent`, about
    /// the pointer; pressed at that zoom, back to where the view was.
    pub(crate) fn zoom_key(&mut self, percent: f32) {
        if let Some((view, went)) = self.zoom.back
            && (went - percent).abs() < 0.01
            && (self.zoom_percent() - percent).abs() < 0.5
        {
            self.ws.view = view;
            self.zoom.back = None;
            return;
        }
        // (Coming back from another key's zoom goes back to the view
        // before either.)
        let from = match self.zoom.back {
            Some((view, went)) if (self.zoom_percent() - went).abs() < 0.5 => view,
            _ => self.ws.view,
        };
        self.zoom_to_percent(percent, self.zoom.pointer);
        self.zoom.back = Some((from, percent));
    }

    /// The zoom of key `n` (1, 2 or 3), in percent.
    pub(crate) fn zoom_key_percent(&self, n: usize) -> f32 {
        match n {
            2 | 3 => self.prefs.zoom_keys[n - 2] as f32,
            _ => 100.0,
        }
    }

    /// A view another tab had: no zoom key's way back applies to it.
    pub(crate) fn forget_zoom_back(&mut self) {
        self.zoom.back = None;
    }

    /// The status bar's zoom: what it is, typed over to set it, and a
    /// menu of the usual ones.
    pub(crate) fn zoom_control(&mut self, ui: &mut egui::Ui) {
        let now = self.zoom_percent();
        let mut open = false;
        let mut chosen: Option<f32> = None;
        let mut fit = false;
        let shown = fmt_percent(now);
        let about = if self.screen_measured() {
            tr("Zoom: 100% is your design's real size on this screen")
        } else {
            tr("Zoom: this display doesn't say how large it is, so 100% is about the real size")
        };
        let r = egui::ComboBox::from_id_salt("zoom")
            .selected_text(egui::RichText::new(&shown).size(11.0))
            .width(48.0)
            .height(420.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                use crate::flyout::{RowIcon, menu_row, menu_separator};
                open = true;
                ui.set_min_width(200.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                // Typed: a number, with or without its %.
                let text = self.zoom.typed.get_or_insert_with(|| format!("{:.0}", now.round()));
                let r = ui.add(
                    egui::TextEdit::singleline(text)
                        .desired_width(184.0)
                        .hint_text(tr("Zoom %")),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if let Some(v) = parse_percent(text) {
                        chosen = Some(v);
                    }
                    ui.close();
                }
                menu_separator(ui);
                for stop in STOPS.iter().rev() {
                    let key = (1..=3)
                        .find(|&n| (self.zoom_key_percent(n) - stop).abs() < 0.01)
                        .map(|n| n.to_string())
                        .unwrap_or_default();
                    let at = (now - stop).abs() < 0.5;
                    if menu_row(ui, RowIcon::None, &fmt_percent(*stop), &key, at, true).clicked() {
                        chosen = Some(*stop);
                        ui.close();
                    }
                }
                // A key's zoom that isn't one of the stops.
                for n in 2..=3 {
                    let k = self.zoom_key_percent(n);
                    if !STOPS.iter().any(|s| (s - k).abs() < 0.01)
                        && menu_row(ui, RowIcon::None, &fmt_percent(k), &n.to_string(), (now - k).abs() < 0.5, true)
                            .clicked()
                    {
                        chosen = Some(k);
                        ui.close();
                    }
                }
                menu_separator(ui);
                let fit_key = self
                    .shortcut_for_action(crate::commands::Action::ZoomFit, Some(crate::commands::Sc {
                        key: egui::Key::Num0, cmd: true, shift: false, alt: false,
                    }))
                    .map(|sc| ui.ctx().format_shortcut(&sc.egui()))
                    .unwrap_or_default();
                if menu_row(ui, RowIcon::None, tr("Zoom to Fit"), &fit_key, false, true).clicked() {
                    fit = true;
                    ui.close();
                }
            })
            .response
            .on_hover_text(about);
        // (Named for what it is, not for the zoom it shows.)
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tr("Zoom level")));
        // (Closed: what's typed starts from the zoom next time.)
        if !open || chosen.is_some() || fit {
            self.zoom.typed = None;
        }
        if let Some(v) = chosen {
            self.zoom_to_percent(v, None);
        } else if fit {
            self.request_fit();
        }
    }
}


/// A zoom as the status bar shows it: whole percent, or one decimal
/// under 10%.
pub fn fmt_percent(v: f32) -> String {
    if v < 9.95 {
        format!("{v:.1}%")
    } else {
        format!("{:.0}%", v.round())
    }
}

/// A typed zoom: "300", "300%", " 2.5 % " (commas as decimal points too).
pub fn parse_percent(s: &str) -> Option<f32> {
    let t = s.trim().trim_end_matches('%').trim().replace(',', ".");
    t.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// The display the window's middle is on (`at`, in the system's points),
/// in device pixels to a millimetre: `None` when it can't be told.
fn display_pixels_per_mm(at: Option<(f64, f64)>, native: f32) -> Option<f32> {
    #[cfg(target_os = "macos")]
    {
        mac::points_per_mm(at).map(|p| p * native)
    }
    #[cfg(target_os = "windows")]
    {
        win::pixels_per_mm(at.map(|(x, y)| (x * native as f64, y * native as f64)))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (at, native);
        None
    }
}

/// Whether a display's two densities (to a millimetre) are believable:
/// square pixels, and within what screens are made at.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
fn believable(x: f64, y: f64, low: f64, high: f64) -> Option<f64> {
    let (a, b) = (x.max(y), x.min(y));
    (x.is_finite() && y.is_finite() && b > low && a < high && (a - b) / a < 0.1).then_some((x + y) / 2.0)
}

#[cfg(target_os = "macos")]
mod mac {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGGetDisplaysWithPoint(point: CGPoint, max: u32, displays: *mut u32, count: *mut u32) -> i32;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayScreenSize(display: u32) -> CGSize;
        fn CGDisplayBounds(display: u32) -> CGRect;
    }

    /// The system's points to a millimetre on the display at `at` (the
    /// main one when it's `None` or off every display).
    pub fn points_per_mm(at: Option<(f64, f64)>) -> Option<f32> {
        // SAFETY: plain CoreGraphics queries with a buffer of one display.
        unsafe {
            let mut id = 0u32;
            let mut n = 0u32;
            let found = at.is_some_and(|(x, y)| {
                CGGetDisplaysWithPoint(CGPoint { x, y }, 1, &mut id, &mut n) == 0 && n > 0
            });
            if !found {
                id = CGMainDisplayID();
            }
            let mm = CGDisplayScreenSize(id);
            let pt = CGDisplayBounds(id).size;
            if mm.width <= 0.0 || mm.height <= 0.0 {
                return None;
            }
            // (A display between 1.5 and 20 points a millimetre: 38 to
            // 500 an inch.)
            super::believable(pt.width / mm.width, pt.height / mm.height, 1.5, 20.0).map(|v| v as f32)
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const MDT_RAW_DPI: i32 = 2;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
    }
    #[link(name = "shcore")]
    unsafe extern "system" {
        fn GetDpiForMonitor(monitor: isize, kind: i32, x: *mut u32, y: *mut u32) -> i32;
    }

    /// The device pixels to a millimetre of the monitor at `at` (in
    /// device pixels; the nearest one).
    pub fn pixels_per_mm(at: Option<(f64, f64)>) -> Option<f32> {
        let (x, y) = at.unwrap_or((0.0, 0.0));
        // SAFETY: plain Win32 queries; the monitor handle isn't kept.
        unsafe {
            let m = MonitorFromPoint(Point { x: x as i32, y: y as i32 }, MONITOR_DEFAULTTONEAREST);
            if m == 0 {
                return None;
            }
            let (mut dx, mut dy) = (0u32, 0u32);
            if GetDpiForMonitor(m, MDT_RAW_DPI, &mut dx, &mut dy) != 0 {
                return None;
            }
            // (Raw densities from 40 to 1000 an inch.)
            super::believable(dx as f64 / 25.4, dy as f64 / 25.4, 40.0 / 25.4, 1000.0 / 25.4).map(|v| v as f32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    fn studio() -> Harness<'static, Studio> {
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 900.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.run_steps(2);
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20">
            <rect id="a" x="0" y="0" width="40" height="20" fill="#aa0000"/></svg>"##;
        assert!(!h.state_mut().run_tool("add_svg", &json!({ "svg": svg, "replace": true })).is_error);
        h.state_mut().request_fit();
        h.run_steps(4);
        h
    }

    #[test]
    fn a_hundred_percent_is_a_millimetre_of_the_screen_for_each_of_the_design() {
        let mut h = studio();
        h.state_mut().zoom_to_percent(100.0, None);
        h.run_steps(1);
        let s = h.state();
        // (No display in a test: 96 of the system's points to an inch.)
        assert!(!s.screen_measured());
        assert!((s.ws.view.scale - 96.0 / 25.4).abs() < 0.01, "{}", s.ws.view.scale);
        assert!((s.zoom_percent() - 100.0).abs() < 0.01);
    }

    #[test]
    fn a_zoom_key_goes_about_the_pointer_and_the_same_key_again_goes_back() {
        let mut h = studio();
        let before = h.state().ws.view;
        let rect = h.state().ws.canvas_rect;
        let at = rect.center() + Vec2::new(120.0, -60.0);
        h.hover_at(at);
        h.run_steps(2);
        let under = before.to_design(rect, at);
        h.key_press(Key::Num3);
        h.run_steps(2);
        assert!((h.state().zoom_percent() - 600.0).abs() < 0.5, "{}", h.state().zoom_percent());
        let v = h.state().ws.view;
        assert!(v.to_design(rect, at).dist(under) < 0.01, "the point under the pointer stays");
        // 1 from there, then 1 again: back to the view before either.
        h.key_press(Key::Num1);
        h.run_steps(2);
        assert!((h.state().zoom_percent() - 100.0).abs() < 0.5);
        h.key_press(Key::Num1);
        h.run_steps(2);
        let after = h.state().ws.view;
        assert!((after.scale - before.scale).abs() < 1e-4 && after.center.dist(before.center) < 1e-6);
        // 2 is the zoom Settings gives it.
        h.state_mut().prefs.zoom_keys[0] = 250;
        h.key_press(Key::Num2);
        h.run_steps(2);
        assert!((h.state().zoom_percent() - 250.0).abs() < 0.5);
    }

    #[test]
    fn view_actual_size_goes_to_a_hundred_percent() {
        let mut h = studio();
        h.state_mut().run_action(crate::commands::Action::ActualSize);
        h.run_steps(2);
        assert!((h.state().zoom_percent() - 100.0).abs() < 0.5);
    }

    #[test]
    fn the_status_bars_zoom_menu_sets_a_zoom_and_one_can_be_typed() {
        let mut h = studio();
        h.get_by_label("Zoom level").click();
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "400%").click();
        h.run_steps(2);
        assert!((h.state().zoom_percent() - 400.0).abs() < 0.5);
        h.get_by_label("Zoom level").click();
        h.run_steps(2);
        let field = h.get_by_role(egui::accesskit::Role::TextInput);
        field.focus();
        h.run_steps(1);
        for _ in 0..4 {
            h.key_press(Key::Backspace);
        }
        h.run_steps(1);
        h.get_by_role(egui::accesskit::Role::TextInput).type_text("150");
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(2);
        assert!((h.state().zoom_percent() - 150.0).abs() < 0.5, "{}", h.state().zoom_percent());
    }

    #[test]
    fn typed_zooms_are_read_with_or_without_their_percent_sign() {
        assert_eq!(parse_percent("300"), Some(300.0));
        assert_eq!(parse_percent(" 300 % "), Some(300.0));
        assert_eq!(parse_percent("2,5%"), Some(2.5));
        assert_eq!(parse_percent("-4"), None);
        assert_eq!(parse_percent("lots"), None);
        assert_eq!(fmt_percent(299.6), "300%");
        assert_eq!(fmt_percent(4.04), "4.0%");
    }

    #[test]
    fn a_display_measured_wrongly_isnt_believed() {
        assert!(believable(5.0, 5.1, 1.5, 20.0).is_some());
        assert!(believable(5.0, 7.0, 1.5, 20.0).is_none(), "pixels that aren't square");
        assert!(believable(0.5, 0.5, 1.5, 20.0).is_none(), "a size no display has");
    }
}
