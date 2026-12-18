//! Pattern Fill: the gallery, the dialog a pattern is named and filed in,
//! and the canvas tab it's drawn in. Arranging swatches never applies them.
use crate::{app::Studio, dialog, icons::Icon, theme};
use eframe::egui::{self, Pos2, Rect, Sense, Stroke, Vec2};
use zigzag::document::Document;
use zigzag::document::patterns::{Lines, Pattern, STARTERS, bounds};
use zigzag::i18n::tr;
use zigzag::params::Kind;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Selection,
    Gallery,
    /// Nothing drawn yet.
    New,
    Svg,
}

pub(crate) struct PatternEditor {
    drawing: Pattern,
    targets: Vec<usize>, // object uids
    source: Source,
    import_error: Option<String>,
    /// The name being typed for a folder that isn't there yet, in place of
    /// the one the drawing is in.
    new_folder: Option<String>,
    /// Its field, just shown, is to be typed in.
    name_folder: bool,
}

// Both numbers are stable tab recovery IDs. Tab indices change on reorder.
// A saved copy acquires its own swatch ID on the first Save.
#[derive(Clone)]
pub(crate) struct PatternTab {
    owner: u32,
    drawing: Pattern,
    // The canvas is normalized when it opens. Preserve the actual swatch
    // (including sub-millimeter detail) until the drawing itself changes.
    canvas: Lines,
    original: Option<Pattern>,
    targets: Vec<usize>,
    source_ids: Vec<Option<u64>>,
    /// A pattern drawn from nothing (or an imported drawing), until it's
    /// saved. It's sized as it's drawn, and goes in the gallery whatever
    /// has become of the shapes it was started from.
    fresh: bool,
}

impl PatternTab {
    // UIDs are assigned afresh on import. Save target positions in the
    // owner's sewing order and validate their swatches before reconnecting.
    pub(crate) fn recovery(&self, studio: &Studio) -> Option<serde_json::Value> {
        let doc = studio.pattern_document(self.owner)?;
        let pack = |p: &Pattern| serde_json::json!([p.id, p.name, p.folder, p.lines]);
        let positions = if self.fresh {
            // (Those it was started from that are still there.)
            let at = |uid: &usize| doc.shapes.iter().position(|s| s.uid == *uid);
            let found = self.targets.iter().zip(&self.source_ids);
            let found: Vec<_> = found.filter_map(|(uid, id)| Some((at(uid)?, *id))).collect();
            return Some(serde_json::json!({
                "owner": self.owner,
                "drawing": pack(&self.drawing),
                "canvas": self.canvas,
                "positions": found.iter().map(|f| f.0).collect::<Vec<_>>(),
                "source_ids": found.iter().map(|f| f.1).collect::<Vec<_>>(),
                "fresh": true,
            }));
        } else if self.original.is_none() {
            self.targets.iter().map(|uid| doc.shapes.iter().position(|s| s.uid == *uid))
                .collect::<Option<Vec<_>>>()?
        } else {
            Vec::new()
        };
        Some(serde_json::json!({
            "owner": self.owner,
            "drawing": pack(&self.drawing),
            "original": self.original.as_ref().map(pack),
            "canvas": self.canvas,
            "positions": positions,
            "source_ids": self.source_ids,
        }))
    }

    fn recovered(studio: &Studio, rec: u32, data: &serde_json::Value) -> Option<Self> {
        let owner = u32::try_from(data["owner"].as_u64()?).ok()?;
        if owner == rec || studio.pattern_document(rec)?.path.is_some() {
            return None;
        }
        let doc = studio.pattern_document(owner)?;
        let fresh = data["fresh"].as_bool() == Some(true);
        let unpack = |v: &serde_json::Value| {
            let (id, name, folder, lines) = serde_json::from_value(v.clone()).ok()?;
            let p = Pattern { id, name, folder, lines };
            // (Nothing in a new one until it's saved.)
            (p.valid() || fresh && p.id == 0 && p.lines.is_empty()).then_some(p)
        };
        let drawing = unpack(&data["drawing"])?;
        let canvas: Lines = serde_json::from_value(data["canvas"].clone()).ok()?;
        let source_ids: Vec<Option<u64>> = serde_json::from_value(data["source_ids"].clone()).ok()?;
        let mut targets = Vec::new();
        let original = if drawing.id == 0 {
            let positions: Vec<usize> = serde_json::from_value(data["positions"].clone()).ok()?;
            if positions.len() != source_ids.len() || !data["original"].is_null() {
                return None;
            }
            for (&i, expected) in positions.iter().zip(&source_ids) {
                let shape = doc.shapes.get(i)?;
                if !fresh && (shape.params.pattern_id != *expected || shape.params.motif.is_none()) {
                    return None;
                }
                targets.push(shape.uid);
            }
            None
        } else {
            let original = unpack(&data["original"])?;
            if original.id != drawing.id || original.builtin() {
                return None;
            }
            // Retain the saved original so Save detects a conflicting edit.
            Some(original)
        };
        Some(Self { owner, drawing, canvas, original, targets, source_ids, fresh })
    }
}

fn pattern_lines(shapes: &[zigzag::svg::Shape]) -> Lines {
    // Gather first, then normalize once. Separate elements retain
    // their relative positions and a fill with a stroke is drawn once.
    use zigzag::svg::Geometry;
    let mut lines = Vec::new();
    for shape in shapes.iter().filter(|s| !s.outline && s.photo.is_none()) {
        match &shape.geometry {
            Geometry::Stroke { lines: paths, .. } => lines.extend(paths.iter().cloned()),
            Geometry::Fill { rings, .. } => {
                lines.extend(rings.iter().cloned().map(|ring| (ring, true)))
            }
        }
    }
    zigzag::design::motif_lines(&Geometry::Stroke { lines, width: 0. })
}

fn title(p: &Pattern) -> &str {
    if p.builtin() { tr(&p.name) } else { &p.name }
}

fn fit(lines: &Lines, rect: Rect) -> (Pos2, f32) {
    let ((x, y), (w, h)) = bounds(lines);
    let scale = (rect.width() / w.max(0.001) as f32).min(rect.height() / h.max(0.001) as f32);
    (
        rect.center() - Vec2::new((x + w * 0.5) as f32, (y + h * 0.5) as f32) * scale,
        scale,
    )
}

fn paint(ui: &egui::Ui, rect: Rect, lines: &Lines, origin: Pos2, scale: f32, width: f32) {
    let pal = theme::pal_ui(ui);
    let painter = ui.painter_at(rect);
    for l in lines.iter().filter(|l| l.len() >= 2) {
        let path: Vec<_> = l
            .iter()
            .map(|&(x, y)| origin + Vec2::new(x as f32, y as f32) * scale)
            .collect();
        painter.add(egui::Shape::line(path, Stroke::new(width, pal.text)));
    }
}

fn folder_label(name: &str) -> &str {
    if name.is_empty() {
        tr("My patterns")
    } else if STARTERS.iter().any(|p| p.folder == name) {
        tr(name)
    } else {
        name
    }
}

/// The tallest the gallery's menu gets.
const GALLERY_HEIGHT: f32 = 250.;

enum GalleryAction {
    Pick(u64),
    Create(String),
    Move(u64, String),
    Reorder(u64, u64),
    ReorderFolder(String, String),
}

struct SwatchDrag(u64);
struct FolderDrag(String);

#[derive(Clone, Default)]
struct FolderFilter {
    selected: Option<String>,
    open: bool,
}

fn drop_outline(ui: &egui::Ui, rect: Rect) {
    ui.painter().rect_stroke(
        rect,
        4.,
        Stroke::new(2., theme::pal_ui(ui).accent),
        egui::StrokeKind::Inside,
    );
}

fn folder_dropdown(
    ui: &mut egui::Ui,
    folders: &[String],
    filter: &mut FolderFilter,
) -> Option<GalleryAction> {
    let all = tr("All");
    let icon = egui::Atom::paint([14., 12.], |ui, args| {
        let p = args.rect.min;
        let c = args.fallback_text_color;
        ui.painter()
            .rect_filled(Rect::from_min_size(p, Vec2::new(6., 5.)), 1.5, c);
        ui.painter().rect_filled(
            Rect::from_min_size(p + Vec2::new(0., 2.), Vec2::new(14., 10.)),
            2.,
            c,
        );
    });
    // (Not a ComboBox, which a swatch dragged over it couldn't open: it
    // looks like one.)
    let side = ui.spacing().icon_width;
    let arrow = egui::Atom::paint([side, side], |ui, args| {
        theme::menu_arrow(ui.painter(), args.rect, args.fallback_text_color);
    });
    let name = filter.selected.as_deref().map_or(all, folder_label);
    let button = egui::Button::new((icon, name, arrow)).truncate();
    let r = ui.add(button).on_hover_text(name);
    if r.clicked() {
        filter.open = !filter.open;
    }
    if r.dnd_hover_payload::<SwatchDrag>().is_some() {
        filter.open = true;
    }
    let mut action = None;
    // A separate open flag keeps the enclosing gallery open while choosing a folder.
    egui::Popup::from_response(&r)
        .open_bool(&mut filter.open)
        .width(156.)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .show(|ui| {
            egui::ScrollArea::vertical()
                .max_height(210.)
                .show(ui, |ui| {
                    if ui
                        .selectable_label(filter.selected.is_none(), all)
                        .clicked()
                    {
                        filter.selected = None;
                        ui.close();
                    }
                    for name in folders {
                        let label = folder_label(name);
                        let item =
                            egui::Button::selectable(filter.selected.as_ref() == Some(name), label)
                                .sense(Sense::click_and_drag())
                                .truncate();
                        let item = ui.add(item).on_hover_text(label);
                        item.dnd_set_drag_payload(FolderDrag(name.clone()));
                        if item.dnd_hover_payload::<SwatchDrag>().is_some() {
                            drop_outline(ui, item.rect);
                            if let Some(drag) = item.dnd_release_payload::<SwatchDrag>() {
                                action = Some(GalleryAction::Move(drag.0, name.clone()));
                                ui.close();
                            }
                        } else if item.dnd_hover_payload::<FolderDrag>().is_some() {
                            drop_outline(ui, item.rect);
                            if let Some(drag) = item.dnd_release_payload::<FolderDrag>()
                                && drag.0 != *name
                            {
                                action = Some(GalleryAction::ReorderFolder(
                                    drag.0.clone(),
                                    name.clone(),
                                ));
                            }
                        } else if item.clicked() {
                            filter.selected = Some(name.clone());
                            ui.close();
                        }
                    }
                });
        });
    action
}

fn gallery(
    ui: &mut egui::Ui,
    settings: &zigzag::document::Settings,
    current: Option<u64>,
    filter: &mut FolderFilter,
) -> Option<GalleryAction> {
    const COLS: usize = 8;
    const TILE: f32 = 24.;
    const GAP: f32 = 3.;
    const WIDTH: f32 = (TILE + GAP) * COLS as f32 - GAP;
    let mut action = None;
    let folders = settings.pattern_folders();
    if filter
        .selected
        .as_ref()
        .is_some_and(|f| !folders.contains(f))
    {
        filter.selected = None;
    }
    ui.spacing_mut().item_spacing = Vec2::splat(GAP);
    ui.spacing_mut().scroll.dormant_handle_opacity = 0.55;
    ui.set_width(WIDTH + ui.spacing().scroll.bar_width + GAP);
    ui.horizontal(|ui| {
        let width = ui.available_width() - 28.;
        ui.allocate_ui(Vec2::new(width, 24.), |ui| {
            ui.set_width(width);
            action = folder_dropdown(ui, &folders, filter);
        });
        if theme::icon_button(ui, Icon::Plus, tr("Create Pattern…"), false, 24.).clicked() {
            action = Some(GalleryAction::Create(
                filter.selected.clone().unwrap_or_default(),
            ));
            ui.close();
        }
    });
    let height = 4. * (TILE + GAP) - GAP;
    egui::ScrollArea::vertical()
        .id_salt(("swatches", &filter.selected))
        .auto_shrink([false, true])
        .min_scrolled_height(height)
        .max_height(height)
        .show(ui, |ui| {
            let pal = theme::pal_ui(ui);
            let mut swatches = settings.swatches();
            if let Some(name) = &filter.selected {
                swatches.retain(|p| settings.gallery.folder(p) == name);
            }
            for row in swatches.chunks(COLS) {
                ui.horizontal(|ui| {
                    for &p in row {
                        let selected = current == Some(p.id);
                        let (rect, r) =
                            ui.allocate_exact_size(Vec2::splat(TILE), Sense::click_and_drag());
                        r.dnd_set_drag_payload(SwatchDrag(p.id));
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, selected, title(p))
                        });
                        if ui.is_rect_visible(rect) {
                            ui.painter().rect_filled(rect, 4., pal.control);
                            if r.hovered() || selected {
                                ui.painter().rect_stroke(
                                    rect,
                                    4.,
                                    Stroke::new(if selected { 2. } else { 1. }, pal.accent),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let (origin, scale) = fit(&p.lines, rect.shrink(4.));
                            paint(ui, rect, &p.lines, origin, scale, 1.2);
                        }
                        if r.dnd_hover_payload::<SwatchDrag>().is_some() {
                            drop_outline(ui, rect);
                        }
                        if let Some(drag) = r.dnd_release_payload::<SwatchDrag>()
                            && drag.0 != p.id
                        {
                            action = Some(GalleryAction::Reorder(drag.0, p.id));
                        } else if r.on_hover_text(title(p)).clicked() {
                            action = Some(GalleryAction::Pick(p.id));
                            ui.close();
                        }
                    }
                });
            }
            // Reach offscreen rows without releasing the drag.
            if !filter.open && egui::DragAndDrop::has_payload_of_type::<SwatchDrag>(ui.ctx()) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if let Some(pos) = ui.ctx().pointer_hover_pos() {
                    let view = ui.clip_rect();
                    let delta = if pos.y < view.top() + 8. {
                        6.
                    } else if pos.y > view.bottom() - 8. {
                        -6.
                    } else {
                        0.
                    };
                    if delta != 0. {
                        ui.scroll_with_delta(Vec2::new(0., delta));
                        ui.ctx().request_repaint();
                    }
                }
            }
        });
    action
}

impl Studio {
    /// The dialog for a new pattern, or for a copy of one in the gallery.
    #[cfg(test)]
    pub(crate) fn show_pattern_dialog(&mut self, new: bool) {
        let mut drawing = zigzag::document::patterns::STARTERS[0].clone();
        drawing.id = 0;
        let source = if new {
            drawing.lines.clear();
            Source::New
        } else {
            Source::Gallery
        };
        self.pattern_editor = Some(PatternEditor::new(drawing, vec![], source));
    }

    pub(crate) fn pattern_source(&self) -> Option<(usize, Vec<usize>)> {
        let indices = self.ed.sel_indices();
        let pair = match indices.as_slice() {
            [i] if !self.ed.doc.is_lettering(*i) => (*i, vec![]),
            _ => self.motif_pair()?,
        };
        self.ed.doc.shapes[pair.0].photo.is_none().then_some(pair)
    }

    pub(crate) fn create_pattern(&mut self) {
        let Some((source, targets)) = self.pattern_source() else {
            return;
        };
        let d = &self.ed.doc;
        let mut lines = zigzag::design::motif_lines(&d.shapes[source].geometry);
        zigzag::editor::tools::agent::simplify_pattern(&mut lines);
        let drawing = Pattern {
            id: 0,
            name: format!("{} {}", tr("Pattern"), d.settings.patterns.len() + 1),
            folder: String::new(),
            lines,
        };
        if !drawing.valid() {
            self.ws.status = zigzag::tr!(
                "Choose a simpler drawing at least {size} across.",
                size = crate::units::fmt_mm(0.2)
            );
            return;
        }
        self.pattern_editor = Some(PatternEditor::new(
            drawing,
            targets.iter().map(|&j| d.shapes[j].uid).collect(),
            Source::Selection,
        ));
    }

    // Return early after structural edits and when the modes have no common settings.
    pub(crate) fn pattern_controls(&mut self, ui: &mut egui::Ui, indices: &[usize]) -> bool {
        let doc = &self.ed.doc;
        let p = &doc.shapes[indices[0]].params;
        let mut mode = p.kind.unwrap_or(Kind::Fill);
        let mixed_mode = indices
            .iter()
            .any(|&i| doc.shapes[i].params.kind.unwrap_or(Kind::Fill) != mode);
        let mixed = indices.iter().any(|&i| {
            let other = &doc.shapes[i].params;
            other.pattern_id != p.pattern_id || (p.pattern_id.is_none() && other.motif != p.motif)
        });
        let current = p
            .pattern_id
            .filter(|_| !mixed)
            .and_then(|id| doc.pattern(id));
        let label = if mixed {
            theme::MIXED
        } else if let Some(pat) = current {
            title(pat)
        } else if p.motif.is_some() {
            tr("Custom")
        } else {
            tr("Choose…")
        };
        let mut action = None;
        let (mut edit, mut remove, mut changed) = (false, false, false);
        theme::form_for(ui, "pattern-fill", true, |fm| {
            fm.row(tr("Pattern"), |ui, lid| {
                let swatch = p.motif.as_ref().filter(|_| !mixed);
                let side = 22.;
                let buttons = if swatch.is_some() { 2. } else { 1. };
                let space = ui.available_width() - buttons * (side + ui.spacing().item_spacing.x);
                let id = ui.make_persistent_id(("pattern-folder", self.session.rec));
                let mut filter = ui
                    .data(|d| d.get_temp::<FolderFilter>(id))
                    .unwrap_or_default();
                use theme::ShowValue as _;
                let menu = egui::ComboBox::from_id_salt("pattern-gallery")
                    .height(GALLERY_HEIGHT)
                    .close_behavior(if filter.open {
                        egui::PopupCloseBehavior::IgnoreClicks
                    } else {
                        egui::PopupCloseBehavior::CloseOnClickOutside
                    })
                    .width(space.clamp(48., 152.))
                    .truncate();
                let name = theme::value_text(ui, label);
                let menu = if let Some(lines) = swatch.filter(|_| space >= 84.) {
                    let icon = egui::Atom::paint([16., 14.], move |ui, args| {
                        let (origin, scale) = fit(lines, args.rect.shrink(1.));
                        paint(ui, args.rect, lines, origin, scale, 1.2);
                    });
                    menu.selected_text((icon, name))
                } else {
                    menu.selected_text(name)
                };
                // ComboBox::width sets a minimum. Constrain its available
                // width too, so long names cannot push Edit and Remove out.
                let before = filter.selected.clone();
                let mut layer = None;
                let picker = ui
                    .allocate_ui(Vec2::new(space.max(40.), side), |ui| {
                        menu.show_value(ui, |ui| {
                            layer = Some(ui.layer_id());
                            gallery(ui, &doc.settings, current.map(|p| p.id), &mut filter)
                        })
                    })
                    .inner;
                // A menu is only ever as tall as it last was, scrolling what's
                // past that: another folder has all the room again, to take
                // what it needs of.
                if let Some(layer) = layer.filter(|_| filter.selected != before)
                    && let Some(mut state) = egui::AreaState::load(ui.ctx(), layer.id)
                    && let Some(size) = &mut state.size
                {
                    size.y = size.y.max(GALLERY_HEIGHT);
                    ui.ctx().memory_mut(|m| m.areas_mut().set_state(layer, state));
                    ui.ctx().request_repaint();
                }
                ui.data_mut(|d| {
                    if picker.inner.is_some() {
                        d.insert_temp(id, filter);
                    } else {
                        d.remove::<FolderFilter>(id);
                    }
                });
                picker.response.labelled_by(lid).on_hover_text(label);
                action = picker.inner.flatten();
                if swatch.is_some() {
                    edit = theme::icon_button(ui, Icon::Pencil, tr("Edit Pattern"), false, side)
                        .clicked();
                }
                remove = theme::icon_control(ui, Icon::Close, tr("Remove"), false, side)
                    .on_hover_text(tr("Back to a plain fill"))
                    .clicked();
            });
            if indices
                .iter()
                .any(|&i| doc.shapes[i].params.motif.is_none())
            {
                return;
            }
            fm.row(tr("Mode"), |ui, _| {
                changed = theme::segmented_of(
                    ui,
                    "pattern-mode",
                    &mut mode,
                    &[(Kind::Fill, tr("Texture")), (Kind::Motif, tr("Motif"))],
                    mixed_mode,
                );
            });
        });
        let picked = match action {
            Some(GalleryAction::Create(folder)) => {
                self.pattern_editor = Some(PatternEditor::new(
                    Pattern {
                        id: 0,
                        name: format!("{} {}", tr("Pattern"), doc.settings.patterns.len() + 1),
                        folder,
                        lines: Vec::new(),
                    },
                    indices.iter().map(|&i| doc.shapes[i].uid).collect(),
                    Source::New,
                ));
                return true;
            }
            Some(GalleryAction::Pick(id)) => Some(id),
            Some(change) => {
                if let Err(e) = self.structural(|d| {
                    match change {
                        GalleryAction::Move(id, folder) => d.settings.move_pattern(id, folder),
                        GalleryAction::Reorder(from, to) => d.settings.reorder_pattern(from, to),
                        GalleryAction::ReorderFolder(from, to) => {
                            d.settings.reorder_folder(from, to)
                        }
                        _ => unreachable!(),
                    }
                    Ok(())
                }) {
                    self.ws.status = e.to_string();
                }
                return true;
            }
            None => None,
        };
        if edit && let Some(lines) = &p.motif {
            let mut drawing = current.cloned().unwrap_or_else(|| Pattern {
                id: 0,
                name: tr("Pattern").into(),
                folder: String::new(),
                lines: lines.clone(),
            });
            if drawing.builtin() {
                drawing.name = format!("{} {}", title(&drawing), doc.settings.patterns.len() + 1);
                drawing.id = 0;
                drawing.folder.clear();
            }
            self.pattern_editor = Some(PatternEditor::new(
                drawing,
                indices.iter().map(|&i| doc.shapes[i].uid).collect(),
                Source::Gallery,
            ));
        }
        if remove {
            self.set_kind_of(indices, Kind::Fill);
            return true;
        }
        if changed || picked.is_some() {
            let swatch = picked.and_then(|id| doc.pattern(id)).cloned();
            if let Err(e) = self.structural(|d| {
                for &i in indices {
                    let p = &mut d.shapes[i].params;
                    if changed {
                        p.kind = Some(mode);
                    }
                    if let Some(pat) = &swatch
                        && p.pattern_id != Some(pat.id)
                    {
                        pat.apply(p, false);
                    }
                }
                Ok(())
            }) {
                self.ws.status = e.to_string();
            }
            return true;
        }
        mixed_mode
    }

    pub(crate) fn import_pattern(&mut self, path: &std::path::Path) {
        let Some(w) = self.pattern_editor.as_mut() else {
            return;
        };
        if !matches!(w.source, Source::New | Source::Svg) {
            return;
        }
        let loaded = zigzag::svg::load_file(path).map(|shapes| {
            let mut lines = pattern_lines(&shapes);
            zigzag::editor::tools::agent::simplify_pattern(&mut lines);
            Pattern {
                id: 0,
                folder: w.drawing.folder.clone(),
                name: path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or(tr("Pattern"))
                    .chars()
                    .take(64)
                    .collect(),
                lines,
            }
        });
        match loaded {
            Ok(drawing) if drawing.valid() => {
                w.source = Source::Svg;
                w.drawing = drawing;
                w.import_error = None;
            }
            _ => {
                w.import_error =
                    Some(tr("Choose a simpler SVG with visible lines or shapes.").into())
            }
        }
    }

    pub(crate) fn pattern_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.pattern_editor.take() else {
            return;
        };
        let (mut save, mut cancel, mut delete) = (false, false, false);
        let (mut import, mut canvas) = (false, false);
        let custom = w.drawing.id != 0;
        let editing = w.source == Source::Gallery;
        let apply = !w.targets.is_empty();
        let folders = self.ed.doc.settings.pattern_folders();
        let modal = dialog::show(
            ctx,
            egui::Id::unique("pattern-editor"),
            dialog::Place::Center,
            |ui| {
                dialog::heading(
                    ui,
                    if editing {
                        tr("Edit Pattern")
                    } else {
                        // (The button's name, less what says it opens this.)
                        tr("Create Pattern…").trim_end_matches('…').trim_end()
                    },
                );
                if editing {
                    dialog::body(
                        ui,
                        if custom {
                            tr("Changes every use of this pattern in the design.")
                        } else {
                            tr("Edits a copy. The original stays in the gallery.")
                        },
                    );
                    ui.add_space(theme::space::S);
                }
                w.fields(ui, &folders);
                if w.source != Source::New {
                    ui.add_space(theme::space::S);
                    w.preview(ui);
                    if custom {
                        delete = ui
                            .button(tr("Remove from gallery"))
                            .on_hover_text(tr("Keep the stitches on each shape."))
                            .clicked();
                    }
                }
                if let Some(err) = &w.import_error {
                    ui.colored_label(theme::pal_ui(ui).warning, err);
                }
                dialog::buttons(ui, |ui| {
                    if w.source == Source::New {
                        canvas = dialog::primary(ui, tr("Create on Canvas"), w.named())
                            .on_hover_text(tr(
                                "Opens this pattern in a tab of its own, with all the drawing tools",
                            ))
                            .clicked();
                        cancel = dialog::secondary(ui, tr("Cancel")).clicked();
                        import = dialog::apart(ui, |ui| {
                            dialog::secondary(ui, tr("Import SVG…")).clicked()
                        });
                    } else {
                        let label = if apply && !editing {
                            tr("Save and Apply")
                        } else {
                            tr("Save")
                        };
                        save = dialog::primary(ui, label, w.drawing.valid()).clicked();
                        cancel = dialog::secondary(ui, tr("Cancel")).clicked();
                        // (Artwork from the canvas is there to be edited
                        // already.)
                        if w.source != Source::Selection {
                            canvas = dialog::apart(ui, |ui| {
                                dialog::secondary(ui, tr("Edit on Canvas")).on_hover_text(tr(
                                    "Opens this pattern in a tab of its own, with all the drawing tools",
                                )).clicked()
                            });
                        }
                    }
                });
            },
        );
        if cancel || modal.should_close() {
            return;
        }
        if canvas {
            if let Err(e) = self.open_pattern_tab(&w) {
                w.import_error = Some(e.to_string());
                self.pattern_editor = Some(w);
            }
            return;
        }
        if !save && !delete {
            self.pattern_editor = Some(w);
            if import {
                let req = crate::file_dialog::Request::open().filter(tr("SVG artwork"), &["svg"]);
                self.file_dialog(req, crate::file_dialog::Then::ImportPattern);
            }
            return;
        }
        let done = self.structural(|d| {
            if delete {
                d.delete_pattern(w.drawing.id);
                return Ok(());
            }
            w.store(d)?;
            Ok(())
        });
        match done {
            Err(e) => self.ws.status = e.to_string(),
            Ok(()) if !apply => {
                self.ws.status = tr("Pattern saved. Select a shape and choose Pattern Fill.").into()
            }
            _ => {}
        }
    }

    /// The bar over a pattern's own tab: what it's for, and the way back to
    /// the design, with the pattern saved or not.
    pub(crate) fn pattern_bar(&mut self, ctx: &egui::Context, rect: Rect) {
        let Some(link) = self.pattern_tabs.get(&self.session.rec) else {
            return;
        };
        let hint = if link.fresh {
            tr("Draw one repeat of the pattern, then save it to your design.")
        } else {
            tr("Edit one repeat of the pattern, then save it to your design.")
        };
        let (mut save, mut cancel) = (false, false);
        egui::Area::new(egui::Id::unique("pattern-bar"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.left_top() + Vec2::new(12.0, 10.0))
            .constrain_to(rect)
            .show(ctx, |ui| {
                ui.set_max_width(theme::canvas_bar_width(rect));
                let p = theme::pal_ui(ui);
                egui::Frame::new()
                    .fill(p.toolbar)
                    .stroke(Stroke::new(1.0, p.separator))
                    .corner_radius(7.0)
                    .inner_margin(egui::Margin::symmetric(
                        theme::space::S as i8,
                        theme::space::XS as i8,
                    ))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = theme::space::XS;
                            save = ui
                                .add(egui::Button::new(tr("Save Pattern")).small())
                                .on_hover_text(tr("Save the pattern and go back to the design"))
                                .clicked();
                            cancel = ui
                                .add(egui::Button::new(tr("Cancel")).small())
                                .on_hover_text(tr("Go back to the design without saving the pattern"))
                                .clicked();
                            ui.add_space(theme::space::XS);
                            ui.label(egui::RichText::new(hint).size(12.0).color(p.secondary));
                        });
                    });
            });
        if save {
            if self.save(None) {
                let said = self.ws.status.clone();
                self.leave_pattern_tab();
                self.ws.status = said;
            }
        } else if cancel {
            self.finish_document_input();
            let link = &self.pattern_tabs[&self.session.rec];
            if pattern_lines(&self.ed.doc.shapes) == link.canvas {
                self.leave_pattern_tab();
            } else {
                // (There's a drawing to lose: asked, as closing the tab does.)
                self.close_tab(self.active_tab());
            }
        }
    }

    /// Where the bar over a pattern's tab ends, for what else goes at the
    /// top of the canvas to keep below it.
    pub(crate) fn pattern_bar_bottom(&self, ctx: &egui::Context, canvas: Rect) -> Option<f32> {
        let last = ctx.memory(|m| m.area_rect(egui::Id::unique("pattern-bar")));
        // (One row, before it's first been drawn.)
        self.is_pattern_tab().then(|| last.map_or(canvas.top() + 40.0, |r| r.bottom()))
    }

    /// Close the pattern's tab in front, and show the design it's for.
    fn leave_pattern_tab(&mut self) {
        let owner = self.pattern_tabs[&self.session.rec].owner;
        self.discard_tab(self.active_tab());
        if let Some(i) = self.tab_of(owner) {
            self.switch_tab(i);
        }
    }
}

fn store_pattern(
    doc: &mut Document,
    drawing: Pattern,
    targets: &[usize],
    source: Source,
) -> anyhow::Result<u64> {
    let new = drawing.id == 0;
    let id = doc.save_pattern(drawing)?;
    if new && !targets.is_empty() {
        let pat = doc.pattern(id).unwrap().clone();
        for shape in &mut doc.shapes {
            if targets.contains(&shape.uid) {
                if source == Source::Selection {
                    shape.params.kind = Some(Kind::Motif);
                    shape.satin_guides = None;
                }
                pat.apply(&mut shape.params, source == Source::Gallery);
            }
        }
    }
    Ok(id)
}

impl Studio {
    fn pattern_document(&self, rec: u32) -> Option<&Document> {
        let i = self.tab_of(rec)?;
        Some(if i == self.active_tab() { &self.ed.doc } else { &self.tabs.list[i].doc })
    }

    pub(crate) fn restore_pattern_link(&mut self, rec: u32, data: &serde_json::Value) {
        if let Some(link) = PatternTab::recovered(self, rec, data) {
            self.pattern_tabs.insert(rec, link);
        }
    }

    pub(crate) fn is_pattern_tab(&self) -> bool {
        self.pattern_tabs.contains_key(&self.session.rec)
    }

    pub(crate) fn detach_pattern_tabs(&mut self, rec: u32) {
        // A closed or replaced design must never receive another tab's edits.
        self.pattern_tabs
            .retain(|&tab, link| tab != rec && link.owner != rec);
    }

    fn open_pattern_tab(&mut self, editor: &PatternEditor) -> anyhow::Result<()> {
        use zigzag::bezier::{Anchor, SubPath};
        use zigzag::geom::P;
        let drawing = editor.prepared();
        let original = self.ed.doc.pattern(drawing.id).cloned();
        let targets = editor.targets.clone();
        let source_ids = targets
            .iter()
            .map(|uid| {
                self.ed
                    .doc
                    .shapes
                    .iter()
                    .find(|s| s.uid == *uid)
                    .and_then(|s| s.params.pattern_id)
            })
            .collect();
        let ((x, y), (w, h)) = bounds(&drawing.lines);
        let fresh = matches!(editor.source, Source::New | Source::Svg);
        let path: zigzag::bezier::BezPath = drawing
            .lines
            .iter()
            .map(|line| SubPath {
                anchors: line
                    .iter()
                    .map(|&(a, b)| {
                        Anchor::corner(P::new((a - x - w / 2.) * 10., (b - y - h / 2.) * 10.))
                    })
                    .collect(),
                closed: false,
            })
            .collect();
        let mut doc = Document::empty();
        doc.name = format!("{} · {}", tr("Pattern"), drawing.name);
        let color = self
            .ed
            .doc
            .shapes
            .iter()
            .find(|s| targets.contains(&s.uid))
            .map_or([40, 40, 40], |s| s.color);
        let drawn = if path.is_empty() {
            None
        } else {
            Some(doc.add_drawing_path(&path, color, Kind::Run)?)
        };
        let changed = drawn.is_some() && original.as_ref() != Some(&drawing);
        let link = PatternTab {
            owner: self.session.rec,
            canvas: pattern_lines(&doc.shapes),
            drawing,
            original,
            targets,
            source_ids,
            fresh,
        };
        self.new_tab();
        self.set_document(doc);
        self.pattern_tabs.insert(self.session.rec, link);
        self.ed.modified = changed;
        self.select_index(drawn);
        self.set_tool(if drawn.is_some() { crate::app::Tool::Direct } else { crate::app::Tool::Pen });
        Ok(())
    }

    pub(crate) fn save_pattern_tab(&mut self) -> bool {
        let mut link = self.pattern_tabs[&self.session.rec].clone();
        let Some(owner) = self.tab_of(link.owner) else {
            return false;
        };
        let canvas = pattern_lines(&self.ed.doc.shapes);
        if canvas.is_empty() {
            self.ws.status = tr("Draw the pattern first, then save it.").into();
            return false;
        }
        if canvas != link.canvas {
            link.drawing.lines = canvas.clone();
            zigzag::editor::tools::agent::simplify_pattern(&mut link.drawing.lines);
            link.canvas = canvas;
        }
        if !link.drawing.valid() {
            self.ws.status = zigzag::tr!(
                "Choose a simpler drawing at least {size} across.",
                size = crate::units::fmt_mm(0.2)
            );
            return false;
        }
        let result = self.visit(owner, |s| {
            let d = &s.ed.doc;
            let id = link.drawing.id;
            // An undo, deletion, or edit in the owner takes precedence over a stale tab.
            let conflict = tr("The original pattern changed. Use Save As to keep this drawing.");
            if let Some(original) = &link.original {
                anyhow::ensure!(d.pattern(id) == Some(original), "{}", conflict);
            } else if link.fresh {
                // (It goes in the gallery in any case, and on the shapes it
                // was started from that haven't been given another since.)
                let kept = |uid: usize, id: Option<u64>| {
                    d.shapes.iter().any(|s| {
                        s.uid == uid
                            && s.params.pattern_id == id
                            && matches!(s.params.kind.unwrap_or(Kind::Fill), Kind::Fill | Kind::Motif)
                    })
                };
                let was = std::mem::take(&mut link.targets);
                link.targets = was
                    .into_iter()
                    .zip(&link.source_ids)
                    .filter(|&(uid, &id)| kept(uid, id))
                    .map(|(uid, _)| uid)
                    .collect();
            } else {
                for (uid, expected) in link.targets.iter().zip(&link.source_ids) {
                    anyhow::ensure!(
                        d.shapes.iter().any(|shape| shape.uid == *uid
                            && shape.params.pattern_id == *expected
                            && shape.params.motif.is_some()),
                        "{}",
                        conflict
                    );
                }
            }
            if link.original.as_ref() != Some(&link.drawing) {
                let mut saved = id;
                let source = if link.fresh { Source::New } else { Source::Gallery };
                s.structural(|doc| {
                    saved = store_pattern(doc, link.drawing.clone(), &link.targets, source)?;
                    Ok(())
                })?;
                link.fresh = false;
                link.drawing.id = saved;
                link.original = Some(link.drawing.clone());
            }
            Ok::<_, anyhow::Error>(s.ed.doc.name.clone())
        });
        match result {
            Ok(name) => {
                self.pattern_tabs.insert(self.session.rec, link);
                self.ed.stable = self.ed.doc.clone();
                self.ed.modified = false;
                self.ws.status = zigzag::tr!("Pattern updated in {design}.", design = name);
                true
            }
            Err(e) => {
                self.ws.status = e.to_string();
                false
            }
        }
    }
}

impl PatternEditor {
    fn new(drawing: Pattern, targets: Vec<usize>, source: Source) -> PatternEditor {
        PatternEditor {
            drawing,
            targets,
            source,
            import_error: None,
            new_folder: None,
            name_folder: false,
        }
    }

    fn named(&self) -> bool {
        !self.drawing.name.trim().is_empty()
    }

    fn prepared(&self) -> Pattern {
        let mut drawing = self.drawing.clone();
        drawing.name = drawing.name.trim().to_owned();
        let typed = self.new_folder.as_deref().map(str::trim).filter(|n| !n.is_empty());
        if let Some(name) = typed {
            // (Stable folder keys in the design, whatever the language: one
            // of the gallery's own, named as it's shown, is that one.)
            drawing.folder = if name == tr("My patterns") {
                String::new()
            } else {
                STARTERS
                    .iter()
                    .find(|p| tr(&p.folder) == name)
                    .map_or(name, |p| &p.folder)
                    .to_owned()
            };
        }
        drawing
    }

    fn store(&self, doc: &mut Document) -> anyhow::Result<u64> {
        store_pattern(doc, self.prepared(), &self.targets, self.source)
    }

    /// The pattern's name, and the folder it's in.
    fn fields(&mut self, ui: &mut egui::Ui, folders: &[String]) {
        egui::Grid::new("pattern-fields").num_columns(2).show(ui, |ui| {
            let label = ui.label(tr("Name"));
            ui.add(
                egui::TextEdit::singleline(&mut self.drawing.name)
                    .desired_width(ui.available_width())
                    .char_limit(64),
            )
            .labelled_by(label.id);
            ui.end_row();
            let label = ui.label(tr("Folder"));
            // A new one's name is typed where the menu was.
            if let Some(name) = &mut self.new_folder {
                let mut back = false;
                ui.horizontal(|ui| {
                    const SIDE: f32 = 22.;
                    let width = ui.available_width() - SIDE - ui.spacing().item_spacing.x;
                    let field = ui
                        .add(
                            egui::TextEdit::singleline(name)
                                .desired_width(width)
                                .hint_text(tr("Folder name"))
                                .char_limit(48),
                        )
                        .labelled_by(label.id);
                    if std::mem::take(&mut self.name_folder) {
                        field.request_focus();
                    }
                    back = theme::icon_button(ui, Icon::Close, tr("Choose a folder"), false, SIDE).clicked();
                });
                if back {
                    self.new_folder = None;
                }
            } else {
                egui::ComboBox::from_id_salt("pattern-folder")
                    .selected_text(folder_label(&self.drawing.folder))
                    .width(ui.available_width())
                    .truncate()
                    .show_ui(ui, |ui| {
                        let mine = String::new();
                        let others = folders.iter().filter(|f| !f.is_empty());
                        for name in std::iter::once(&mine).chain(others) {
                            let on = self.drawing.folder == *name;
                            if ui.selectable_label(on, folder_label(name)).clicked() {
                                self.drawing.folder = name.clone();
                            }
                        }
                        ui.separator();
                        if ui.selectable_label(false, tr("New Folder…")).clicked() {
                            self.new_folder = Some(String::new());
                            self.name_folder = true;
                        }
                    })
                    .response
                    .labelled_by(label.id);
            }
            ui.end_row();
        });
    }

    /// The drawing: one repeat, as large as fits.
    fn preview(&self, ui: &mut egui::Ui) {
        let (rect, r) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 170.), Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tr("Pattern")));
        ui.painter().rect_filled(rect, 5., theme::pal_ui(ui).control);
        let (origin, scale) = fit(&self.drawing.lines, rect.shrink(18.));
        paint(ui, rect, &self.drawing.lines, origin, scale, 1.5);
    }
}
