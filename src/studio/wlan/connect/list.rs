//! Fixed controls and column geometry shared by the Connect lists.
use super::*;
use crate::{
    dialog,
    icons::{self, Icon},
};
use egui::{Align2, Color32, FontId, Rect, Sense, pos2, vec2};

const VISIBLE_ROWS: usize = 9;
const ROW: f32 = 28.;
const INSET: f32 = 12.;
const STATUS: f32 = 106.;
const VALUE: f32 = 98.;

pub(super) fn header(ui: &mut egui::Ui, title: &str, device: &str, enabled: bool) -> bool {
    ui.set_width(410.);
    let clicked = ui
        .horizontal(|ui| {
            ui.label(egui::RichText::new(title).font(crate::theme::semibold(15.)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled(enabled, egui::Button::new(tr("Refresh")))
                    .clicked()
            })
            .inner
        })
        .inner;
    dialog::body(ui, device);
    clicked
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Columns {
    Files,
    History,
}

impl Columns {
    fn name_left(self, r: Rect) -> f32 {
        r.left() + INSET + if self == Self::History { 18. } else { 0. }
    }

    pub(super) fn show(self, ui: &mut egui::Ui, rows: impl FnOnce(&mut egui::Ui)) {
        let p = pal_ui(ui);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let label = |x, align, text: &str| {
                ui.painter().text(
                    pos2(x, r.center().y),
                    align,
                    text,
                    crate::theme::semibold(12.),
                    p.secondary,
                );
            };
            label(self.name_left(r), Align2::LEFT_CENTER, tr("Name"));
            if self == Self::History {
                label(
                    r.right() - INSET - VALUE - STATUS,
                    Align2::LEFT_CENTER,
                    tr("Status"),
                );
            }
            label(
                r.right() - INSET,
                Align2::RIGHT_CENTER,
                if self == Self::History {
                    tr("Time")
                } else {
                    tr("Size")
                },
            );
            ui.painter()
                .hline(r.x_range(), r.bottom(), (1., p.separator));
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(ROW * VISIBLE_ROWS as f32)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    rows(ui);
                });
            ui.painter()
                .hline(r.x_range(), ui.min_rect().bottom(), (1., p.separator));
        });
    }
}

fn stripe(ui: &egui::Ui, index: usize, r: Rect) {
    if index % 2 == 0 {
        let p = pal_ui(ui);
        ui.painter()
            .rect_filled(r, 0., if p.dark { p.dock } else { p.control });
    }
}

fn loader(ui: &egui::Ui, r: Rect) {
    if ui.is_rect_visible(r) {
        crate::agent::spinner(
            ui.painter(),
            pos2(r.right() - INSET - 7., r.center().y),
            5.5,
            pal_ui(ui).secondary,
            ui.input(|i| i.time),
        );
    }
}

// Reserve the same viewport before and after a listing arrives. Empty rows
// never receive focus or respond to clicks.
pub(super) fn fill_files(ui: &mut egui::Ui, count: usize, loading: bool, empty: bool) {
    for i in count..VISIBLE_ROWS {
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        stripe(ui, i, r);
        if loading {
            response.widget_info(|| egui::WidgetInfo::new(egui::Role::ProgressIndicator));
            loader(ui, r);
        } else if empty && i == 0 {
            let label = tr("No files on the stick.");
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
            ui.painter().text(
                pos2(r.left() + INSET, r.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(13.),
                pal_ui(ui).secondary,
            );
        }
    }
}

pub(super) enum Row<'a> {
    File {
        selected: bool,
        deleting: bool,
    },
    Transfer {
        open: bool,
        status: &'a str,
        color: Color32,
    },
}

impl Row<'_> {
    pub(super) fn show(self, ui: &mut egui::Ui, index: usize, name: &str, value: &str) -> bool {
        let p = pal_ui(ui);
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        let painter = ui.painter();
        let selected = matches!(self, Self::File { selected: true, .. });
        let fg = if selected {
            ui.visuals().selection.stroke.color
        } else {
            p.text
        };
        if selected {
            painter.rect_filled(r, 0., ui.visuals().selection.bg_fill);
        } else {
            stripe(ui, index, r);
            if response.hovered() || response.has_focus() {
                painter.rect_filled(r, 0., p.hover);
            }
        }
        let y = r.center().y;
        let right = r.right() - INSET;
        let (cols, end) = match self {
            Row::File { selected, .. } => {
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::ListItem,
                        ui.is_enabled(),
                        selected,
                        name,
                    )
                });
                (Columns::Files, right - VALUE)
            }
            Row::Transfer {
                open,
                status,
                color,
            } => {
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        [name, status, value].join(" · "),
                    )
                });
                let arrow = Rect::from_center_size(pos2(r.left() + INSET + 5., y), vec2(12., 12.));
                icons::paint(
                    painter,
                    arrow,
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    p.secondary,
                );
                let x = right - VALUE - STATUS;
                painter.text(
                    pos2(x, y),
                    Align2::LEFT_CENTER,
                    status,
                    FontId::proportional(13.),
                    color,
                );
                (Columns::History, x)
            }
        };
        if matches!(self, Self::File { deleting: true, .. }) {
            loader(ui, r);
        } else {
            painter.text(
                pos2(right, y),
                Align2::RIGHT_CENTER,
                value,
                FontId::proportional(13.),
                if selected { fg } else { p.secondary },
            );
        }
        let left = cols.name_left(r);
        let mut job = egui::text::LayoutJob::simple_singleline(
            name.to_owned(),
            FontId::proportional(13.),
            fg,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width((end - left - 8.).max(0.));
        let galley = painter.layout_job(job);
        let truncated = galley.elided;
        painter.galley(pos2(left, y - galley.size().y / 2.), galley, fg);
        let clicked = response.clicked();
        if truncated {
            response.on_hover_text(name);
        }
        clicked
    }
}
