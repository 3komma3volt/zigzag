//! Pattern Fill swatches live with the design. Objects retain their own
//! stitchable lines as well, so a pasted object works without its library.
use super::{Document, Settings, decode_ignored, encode_ignored};
use crate::params::{Kind, Params, format_motif, parse_motif};
use std::sync::LazyLock;

pub type Lines = Vec<Vec<(f64, f64)>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub id: u64,
    pub name: String,
    pub folder: String,
    pub lines: Lines,
}

// Fixed ids let the built-ins move in the gallery without breaking links.
// Each path meets the next copy at the same height. In running-stitch
// mode the connector is visible, so it is part of the drawing.
#[rustfmt::skip]
pub static STARTERS: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    let tile = |id, folder: &str, name: &str, points: &[(i32, i32)]| Pattern {
        id,
        name: name.into(),
        folder: folder.into(),
        lines: vec![points.iter().map(|&(x,y)| (x as f64 / 2., y as f64 / 2.)).collect()],
    };
    vec![
        tile(1, "Borders", "Waves", &[(0,4), (2,1), (4,0), (6,1), (8,4), (10,7), (12,8), (14,7), (16,4)]),
        tile(2, "Geometric", "Chevrons", &[(0,6), (6,0), (12,6)]),
        tile(3, "Borders", "Scallops", &[(0,0), (1,3), (3,5), (6,6), (9,5), (11,3), (12,0)]),
        tile(4, "Geometric", "Diamonds", &[(0,5), (5,0), (10,5), (5,10), (0,5), (5,0), (10,5)]),
        tile(5, "Decorative", "Hearts", &[(0,13), (5,15), (10,17), (5,12), (2,8), (2,4), (4,1), (7,1), (10,4), (13,1), (16,1), (18,4), (18,8), (15,12), (10,17), (15,15), (20,13)]),
        tile(6, "Decorative", "Stars", &[(0,6), (2,6), (7,5), (9,0), (11,5), (16,6), (12,10), (13,15), (9,12), (5,15), (6,10), (2,6), (9,8), (16,6), (18,6)]),
        tile(7, "Floral", "Daisies", &[(0,9), (3,8), (7,9), (10,9), (7,5), (8,2), (10,1), (12,2), (13,5), (10,9), (13,5), (17,4), (19,6), (18,9), (14,10), (10,9), (15,11), (16,14), (14,17), (11,16), (10,9), (9,16), (6,17), (4,14), (5,11), (10,9), (6,10), (2,9), (1,6), (3,4), (7,5), (10,9), (14,10), (18,9), (20,9)]),
        tile(8, "Nature", "Leaves", &[(0,10), (3,6), (8,2), (14,0), (12,5), (8,9), (4,10), (0,10), (7,6), (14,0), (16,5), (18,10)]),
        tile(9, "Texture", "Loops", &[(0,10), (4,9), (8,6), (10,3), (9,1), (7,0), (5,1), (4,4), (5,7), (8,10), (12,11), (14,10)]),
        tile(10, "Decorative", "Bows", &[(0,6), (2,5), (3,2), (5,2), (10,6), (14,9), (17,9), (18,5), (17,2), (15,2), (10,6), (7,12), (10,6), (13,12), (10,6), (6,9), (3,9), (2,5), (5,2), (10,6), (15,2), (18,5), (20,6)]),
        tile(11, "Floral", "Tulips", &[(0,14), (4,16), (8,14), (8,9), (5,8), (3,5), (2,0), (6,3), (8,0), (10,3), (14,0), (13,5), (11,8), (8,9), (8,14), (12,16), (16,14)]),
        tile(12, "Decorative", "Sparkles", &[(0,8), (6,6), (8,0), (10,6), (16,8), (10,10), (8,16), (6,10), (0,8), (8,8), (16,8)]),
        tile(13, "Floral", "Rosebud", &[(0,15), (4,17), (9,15), (9,11), (4,9), (2,5), (4,1), (9,0), (14,2), (15,6), (12,9), (8,8), (6,5), (9,3), (12,5), (9,6), (6,5), (4,9), (9,11), (9,15), (14,13), (18,15)]),
        tile(14, "Floral", "Lotus", &[(0,12), (5,14), (10,12), (6,11), (2,7), (1,3), (6,5), (10,12), (7,5), (10,0), (13,5), (10,12), (14,5), (19,3), (18,7), (14,11), (10,12), (15,14), (20,12)]),
        tile(15, "Floral", "Bellflower", &[(0,4), (4,1), (8,2), (10,5), (7,7), (6,11), (3,14), (8,13), (10,16), (12,13), (17,14), (14,11), (13,7), (10,5), (13,2), (16,1), (20,4)]),
        tile(16, "Floral", "Lavender", &[(0,17), (5,19), (8,17), (8,13), (3,12), (2,8), (6,9), (8,13), (8,9), (4,7), (3,3), (7,5), (8,9), (7,3), (9,0), (11,3), (8,9), (12,5), (15,4), (14,8), (8,9), (8,13), (12,10), (15,10), (14,14), (8,13), (8,17), (12,19), (18,17)]),
        tile(17, "Floral", "Poppy", &[(0,14), (4,16), (10,14), (10,10), (6,12), (2,10), (1,6), (5,5), (4,2), (8,0), (11,3), (15,1), (18,4), (16,7), (19,9), (15,12), (10,10), (8,7), (10,5), (13,7), (10,10), (10,14), (16,16), (20,14)]),
        tile(18, "Floral", "Clover", &[(0,13), (5,15), (9,9), (4,11), (1,9), (1,6), (4,4), (9,9), (5,3), (7,0), (11,0), (13,3), (9,9), (15,4), (18,6), (18,9), (15,11), (9,9), (14,15), (18,13)]),
        tile(19, "Texture", "Pebbles", &[(0,6), (1,3), (4,1), (8,2), (10,6), (9,9), (6,11), (2,10), (0,6), (2,10), (6,11), (9,9), (10,6), (12,3), (16,4), (17,6), (15,9), (12,9), (10,6), (12,3), (16,4), (17,6)]),
        tile(20, "Texture", "Ripples", &[(0,4), (2,2), (5,1), (8,2), (10,4), (12,6), (15,7), (18,6), (20,4), (22,0), (24,4)]),
        tile(21, "Texture", "Herringbone", &[(0,5), (6,0), (6,4), (0,9), (6,4), (12,9), (12,5), (6,0), (12,5)]),
        tile(22, "Texture", "Basket weave", &[(0,6), (3,0), (5,1), (2,7), (4,8), (7,2), (13,5), (12,7), (6,4), (5,6), (11,9), (14,3), (16,4), (13,10), (15,11), (18,6)]),
        tile(23, "Texture", "Stipple", &[(0,6), (2,3), (5,4), (6,7), (4,10), (7,12), (10,9), (9,4), (11,0), (15,1), (15,4), (12,6), (13,10), (17,11), (19,8), (18,5), (20,3), (22,6)]),
        tile(24, "Texture", "Cable", &[(0,5), (3,1), (6,0), (9,2), (15,8), (18,10), (21,9), (24,5), (21,1), (18,0), (15,2), (9,8), (6,10), (3,9), (0,5), (3,1), (6,0), (9,2), (15,8), (18,10), (21,9), (24,5)]),
        tile(25, "Texture", "Fish scales", &[(0,0), (1,4), (4,7), (8,8), (12,7), (15,4), (16,0), (12,3), (8,4), (4,3), (0,0), (1,4), (4,7), (8,8), (12,7), (15,4), (16,0)]),
        tile(26, "Geometric", "Hexagons", &[(0,6), (3,0), (9,2), (12,6), (9,12), (3,10), (0,6), (3,0), (9,2), (12,6)]),
        tile(27, "Geometric", "Triangles", &[(0,9), (6,0), (12,9), (6,7), (0,9), (6,0), (12,9)]),
        tile(28, "Geometric", "Hourglasses", &[(0,5), (3,0), (13,10), (16,5), (13,0), (3,10), (0,5), (3,0), (8,5), (13,0), (16,5)]),
        tile(29, "Geometric", "Crosses", &[(0,5), (5,0), (15,10), (10,5), (15,0), (5,10), (10,5), (15,0), (20,5)]),
        tile(30, "Geometric", "Cubes", &[(0,3), (6,0), (12,3), (12,10), (6,13), (0,10), (0,3), (6,6), (6,13), (6,6), (12,3)]),
        tile(31, "Geometric", "Kites", &[(0,6), (6,0), (12,6), (6,16), (0,6), (6,0), (6,16), (12,6)]),
        tile(32, "Nature", "Mountains", &[(0,11), (5,4), (8,8), (14,0), (22,11), (17,4), (14,7), (11,4), (14,0), (22,11)]),
        tile(33, "Nature", "Pines", &[(0,15), (7,13), (7,10), (1,12), (5,7), (2,8), (7,0), (12,8), (9,7), (13,12), (7,10), (7,13), (14,15)]),
        tile(34, "Nature", "Butterflies", &[(0,7), (2,2), (5,1), (10,8), (8,3), (10,8), (12,3), (10,8), (15,1), (18,2), (20,7), (14,9), (17,13), (14,16), (10,8), (6,16), (3,13), (6,9), (0,7), (6,9), (10,8), (14,9), (20,7)]),
        tile(35, "Nature", "Feathers", &[(0,14), (5,12), (7,6), (10,3), (17,0), (15,6), (12,9), (5,12), (10,8), (9,4), (10,8), (15,6), (10,8), (17,0), (10,8), (5,12), (11,14), (15,12), (20,14)]),
        tile(36, "Nature", "Sprigs", &[(0,11), (4,8), (3,2), (8,4), (4,8), (9,6), (11,1), (16,0), (14,5), (9,6), (13,10), (17,8), (20,11), (16,13), (13,10), (20,11)]),
        tile(37, "Nature", "Suns", &[(0,8), (5,8), (6,5), (3,2), (6,5), (9,4), (9,0), (9,4), (12,5), (15,2), (12,5), (13,8), (12,11), (15,14), (12,11), (9,12), (9,16), (9,12), (6,11), (3,14), (6,11), (5,8), (6,5), (9,4), (12,5), (13,8), (18,8)]),
        tile(38, "Nature", "Clouds", &[(0,9), (3,11), (7,10), (3,11), (1,8), (2,5), (5,4), (7,1), (11,0), (14,3), (14,5), (17,4), (20,7), (18,10), (13,11), (9,9), (7,10), (9,9), (13,11), (18,10), (22,9)]),
        tile(39, "Borders", "Greek key", &[(0,12), (0,0), (9,2), (9,9), (5,8), (5,5), (3,5), (3,12), (13,12)]),
        tile(40, "Borders", "Arches", &[(0,12), (1,7), (4,3), (8,0), (12,3), (15,7), (16,12), (13,9), (12,6), (8,3), (4,6), (3,9), (0,12), (1,7), (4,3), (8,0), (12,3), (15,7), (16,12)]),
        tile(41, "Borders", "Lace", &[(0,0), (2,6), (6,9), (8,7), (6,5), (4,7), (6,9), (4,12), (6,14), (8,12), (6,9), (10,6), (12,0)]),
        tile(42, "Borders", "Vine", &[(0,8), (4,5), (7,1), (11,0), (9,4), (4,5), (9,6), (14,10), (16,14), (20,15), (19,11), (14,10), (18,9), (22,8)]),
        tile(43, "Borders", "Braids", &[(0,6), (4,1), (8,6), (12,11), (16,6), (12,1), (8,6), (4,11), (0,6), (4,3), (8,8), (12,3), (16,6)]),
        tile(44, "Borders", "Pickets", &[(0,12), (2,10), (2,3), (5,0), (8,3), (8,10), (10,12)]),
        tile(45, "Decorative", "Crowns", &[(0,10), (4,13), (9,14), (14,13), (18,10), (15,12), (18,2), (12,6), (9,0), (6,6), (0,2), (3,12), (9,10), (15,12), (18,10)]),
        tile(46, "Decorative", "Snowflakes", &[(0,9), (9,9), (9,0), (9,4), (6,2), (9,4), (12,2), (9,4), (9,9), (16,5), (13,7), (13,4), (13,7), (16,8), (13,7), (9,9), (16,14), (9,9), (9,18), (9,14), (6,16), (9,14), (12,16), (9,14), (9,9), (2,14), (9,9), (2,5), (9,9), (18,9)]),
        tile(47, "Decorative", "Moons", &[(0,12), (4,15), (9,16), (14,14), (16,10), (12,12), (8,11), (6,8), (7,4), (11,1), (6,1), (2,4), (1,8), (4,15), (9,16), (14,14), (18,12)]),
        tile(48, "Decorative", "Ribbons", &[(0,13), (4,15), (13,5), (12,2), (9,0), (6,2), (5,5), (14,15), (18,13)]),
    ]
});

pub fn bounds(lines: &Lines) -> ((f64, f64), (f64, f64)) {
    let (mut x, mut y, mut r, mut b) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for &(a, c) in lines.iter().flatten() {
        x = x.min(a);
        y = y.min(c);
        r = r.max(a);
        b = b.max(c);
    }
    ((x, y), (r - x, b - y))
}

impl Pattern {
    pub fn builtin(&self) -> bool {
        self.id > 0 && self.id < 100
    }
    pub fn valid(&self) -> bool {
        let (_, (w, h)) = bounds(&self.lines);
        !self.name.trim().is_empty()
            && self.folder.chars().count() <= 48
            && self.name.chars().count() <= 64
            && w.max(h) >= 0.2
            && w.max(h) < 1e5
            && self.lines.iter().all(|l| l.len() >= 2)
            && self
                .lines
                .iter()
                .flatten()
                .all(|(x, y)| x.is_finite() && y.is_finite())
            && self.lines.iter().map(Vec::len).sum::<usize>() <= 400
    }
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.splitn(3, ',');
        let id = parts.next()?.parse().ok()?;
        let label = parts.next()?;
        // Slashes inside either name are percent-encoded. Older files have
        // just the swatch name and belong to the default custom folder.
        let (folder, name) = label.split_once('/').unwrap_or(("", label));
        let folder = decode_ignored(folder)?;
        let name = decode_ignored(name)?;
        let lines = parse_motif(parts.next()?)?;
        let pat = Self {
            id,
            name,
            folder,
            lines,
        };
        (id >= 100 && pat.valid()).then_some(pat)
    }
    pub(super) fn encode(&self) -> String {
        let name = encode_ignored(&self.name);
        let label = if self.folder.is_empty() {
            name
        } else {
            format!("{}/{name}", encode_ignored(&self.folder))
        };
        format!("{},{},{}", self.id, label, format_motif(&self.lines))
    }

    /// Edited copies keep the size, layout and explicit tile of each use.
    pub fn apply(&self, p: &mut Params, keep_size: bool) {
        let ((x, y), (w, h)) = bounds(&self.lines);
        let size = keep_size
            .then_some(p.motif.as_ref())
            .flatten()
            .map(|lines| {
                let (_, (a, b)) = bounds(lines);
                a.max(b)
            })
            .unwrap_or(w.max(h).clamp(1.5, 30.));
        let k = size / w.max(h);
        let round = |v: f64| (v * 1000.).round() / 1000.;
        p.motif = Some(
            self.lines
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|&(a, b)| (round((a - x) * k), round((b - y) * k)))
                        .collect()
                })
                .collect(),
        );
        p.pattern_id = Some(self.id);
        if !keep_size {
            // Leave breathing room between starter rows. Scallops and
            // diamonds deliberately interlock in the default brick layout.
            p.tile = (self.builtin() && !matches!(self.id, 3 | 4))
                .then(|| (round(w * k), round(h * k + 1.5)));
        }
        // A horizontal or vertical drawing still needs a repeat distance.
        if p.tile.is_none() && w.min(h) * k < 1.5 {
            p.tile = Some((round((w * k).max(2.)), round((h * k).max(2.))));
        }
    }
}

impl Params {
    /// Both sewing modes share one tile. Keep the SVG stitch kinds and
    /// legacy motif coordinates compatible with earlier versions.
    pub fn stitch_style(&self) -> Kind {
        match self.kind.unwrap_or(Kind::Fill) {
            Kind::Fill if self.motif.is_some() => Kind::Motif,
            k => k,
        }
    }
    pub fn clear_pattern(&mut self) {
        self.pattern_id = None;
        self.motif = None;
        self.layout = None;
        self.tile = None;
        self.only_pattern = None;
    }
}

/// Organization is local to a design. The built-in artwork stays shared.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gallery {
    order: Vec<u64>,
    folders: Vec<String>,
    moved: std::collections::BTreeMap<u64, String>,
}

impl Gallery {
    pub(super) fn encode(&self) -> String {
        let order = self.order.iter().map(u64::to_string).collect::<Vec<_>>();
        let folders = self
            .folders
            .iter()
            .map(|f| encode_ignored(f))
            .collect::<Vec<_>>();
        let moved = self
            .moved
            .iter()
            .map(|(id, f)| format!("{id}/{}", encode_ignored(f)))
            .collect::<Vec<_>>();
        format!(
            "{};{};{}",
            order.join(","),
            folders.join(","),
            moved.join(",")
        )
    }

    pub(super) fn parse(s: &str) -> Self {
        let mut parts = s.split(';');
        let order = parts
            .next()
            .unwrap_or_default()
            .split(',')
            .filter_map(|id| id.parse().ok())
            .collect();
        let folders = parts
            .next()
            .filter(|v| !v.is_empty())
            .into_iter()
            .flat_map(|v| v.split(','))
            .filter_map(decode_ignored)
            .collect();
        let moved = parts
            .next()
            .unwrap_or_default()
            .split(',')
            .filter_map(|pair| {
                let (id, name) = pair.split_once('/')?;
                let id = id.parse().ok()?;
                let name = decode_ignored(name)?;
                (id < 100 && name.chars().count() <= 48).then_some((id, name))
            })
            .collect();
        Self {
            order,
            folders,
            moved,
        }
    }

    pub fn folder<'a>(&'a self, p: &'a Pattern) -> &'a str {
        self.moved.get(&p.id).unwrap_or(&p.folder)
    }
}

fn reposition<T: PartialEq>(items: &mut Vec<T>, from: &T, to: &T) {
    if let (Some(i), Some(j)) = (
        items.iter().position(|x| x == from),
        items.iter().position(|x| x == to),
    ) {
        let item = items.remove(i);
        items.insert(j, item);
    }
}

impl Settings {
    pub fn swatches(&self) -> Vec<&Pattern> {
        let mut all: Vec<_> = self.patterns.iter().rev().chain(STARTERS.iter()).collect();
        if !self.gallery.order.is_empty() {
            let ranks: std::collections::HashMap<_, _> = self
                .gallery
                .order
                .iter()
                .enumerate()
                .map(|(i, &id)| (id, i + 1))
                .collect();
            // A freshly saved drawing appears at the front.
            all.sort_by_key(|p| ranks.get(&p.id).copied().unwrap_or(0));
        }
        all
    }

    pub fn pattern_folders(&self) -> Vec<String> {
        let mut folders = vec![String::from("Floral"), String::from("Texture")];
        for name in STARTERS
            .iter()
            .map(|p| &p.folder)
            .chain(self.patterns.iter().map(|p| &p.folder))
            .chain(self.gallery.moved.values())
        {
            if !folders.contains(name) {
                folders.push(name.clone());
            }
        }
        if !self.gallery.folders.is_empty() {
            folders.sort_by_key(|name| {
                self.gallery
                    .folders
                    .iter()
                    .position(|f| f == name)
                    .unwrap_or(usize::MAX)
            });
        }
        folders
    }

    pub fn move_pattern(&mut self, id: u64, folder: String) {
        if let Some(p) = self.patterns.iter_mut().find(|p| p.id == id) {
            p.folder = folder;
        } else if let Some(p) = STARTERS.iter().find(|p| p.id == id) {
            if folder == p.folder {
                self.gallery.moved.remove(&id);
            } else {
                self.gallery.moved.insert(id, folder);
            }
        }
    }

    pub fn reorder_pattern(&mut self, from: u64, to: u64) {
        let mut ids = self.swatches().iter().map(|p| p.id).collect();
        reposition(&mut ids, &from, &to);
        self.gallery.order = ids;
    }

    pub fn reorder_folder(&mut self, from: String, to: String) {
        let mut folders = self.pattern_folders();
        reposition(&mut folders, &from, &to);
        self.gallery.folders = folders;
    }
}

impl Document {
    pub fn pattern(&self, id: u64) -> Option<&Pattern> {
        self.settings
            .patterns
            .iter()
            .chain(STARTERS.iter())
            .find(|s| s.id == id)
    }
    pub fn save_pattern(&mut self, mut drawing: Pattern) -> anyhow::Result<u64> {
        anyhow::ensure!(drawing.valid(), "invalid pattern");
        if drawing.id == 0 || drawing.builtin() {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            drawing.name.hash(&mut hash);
            format_motif(&drawing.lines).hash(&mut hash);
            drawing.id = hash.finish().max(100);
            while self.pattern(drawing.id).is_some() {
                drawing.id = drawing.id.wrapping_add(1).max(100);
            }
            let id = drawing.id;
            self.settings.patterns.push(drawing);
            return Ok(id);
        }
        let slot = self
            .settings
            .patterns
            .iter_mut()
            .find(|p| p.id == drawing.id)
            .ok_or_else(|| anyhow::anyhow!("missing pattern"))?;
        if slot.lines != drawing.lines {
            for s in &mut self.shapes {
                if s.params.pattern_id == Some(drawing.id) {
                    drawing.apply(&mut s.params, true);
                }
            }
        }
        let id = drawing.id;
        *slot = drawing;
        Ok(id)
    }
    pub fn delete_pattern(&mut self, id: u64) {
        self.settings.patterns.retain(|p| p.id != id);
        self.settings.gallery.order.retain(|&item| item != id);
        for shape in &mut self.shapes {
            if shape.params.pattern_id == Some(id) {
                shape.params.pattern_id = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square() -> Document {
        Document::from_svg(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect width="40" height="40"/></svg>"#, "Patterns", None).unwrap()
    }

    #[test]
    fn starters_sew_in_both_modes() {
        let mut d = square();
        let plain = d.plan().stitch_count();
        let mut ids = std::collections::HashSet::new();
        let mut problems_found = Vec::new();
        for pat in STARTERS.iter() {
            assert!(pat.valid() && pat.builtin() && ids.insert(pat.id));
            for kind in [Kind::Fill, Kind::Motif] {
                let p = &mut d.shapes[0].params;
                pat.apply(p, false);
                p.kind = Some(kind);
                assert_eq!(p.stitch_style(), Kind::Motif);
                let m = crate::design::shape_motif(p).unwrap();
                let problems = crate::stitch::motif::problems(
                    &m,
                    kind == Kind::Fill,
                    p.fill_angle().to_radians(),
                );
                if !problems.is_empty() {
                    problems_found.push((&pat.name, problems));
                }
                let plan = d.plan();
                assert!(
                    plan.stitch_count() > 0 && plan.stitch_count() != plain,
                    "{} {:?}: {:?}",
                    pat.name,
                    kind,
                    plan.notes
                );
            }
        }
        assert!(problems_found.is_empty(), "{problems_found:?}");
    }

    #[test]
    fn a_shared_drawing_updates_both_modes_without_replacing_their_settings() {
        let mut d = square();
        let mut custom = STARTERS[0].clone();
        custom.id = d.save_pattern(custom.clone()).unwrap();
        let mut other = d.shapes[0].clone();
        other.uid += 1;
        d.shapes.push(other);
        for (s, kind) in d.shapes.iter_mut().zip([Kind::Fill, Kind::Motif]) {
            s.params.kind = Some(kind);
            custom.apply(&mut s.params, false);
        }
        let p = &mut d.shapes[1].params;
        p.tile = Some((17., 9.));
        for (x, y) in p.motif.as_mut().unwrap().iter_mut().flatten() {
            *x *= 2.;
            *y *= 2.;
        }
        custom.lines[0][1] = (1., 1.);
        d.save_pattern(custom).unwrap();
        for (i, kind) in [Kind::Fill, Kind::Motif].iter().enumerate() {
            let p = &d.shapes[i].params;
            assert_eq!(p.kind, Some(*kind));
            let scale = (i + 1) as f64;
            assert_eq!(p.motif.as_ref().unwrap()[0][1], (scale, scale));
        }
        assert_eq!(d.shapes[1].params.tile, Some((17., 9.)));
        assert_eq!(STARTERS[0].lines[0][1], (1., 0.5));
    }

    #[test]
    fn gallery_moves_round_trip_without_affecting_stitches() {
        let mut d = square();
        let before = d.settings.clone();
        let name = "Project / ✿, ;".to_string();
        d.settings.move_pattern(1, name.clone());
        d.settings.reorder_folder(name.clone(), "Floral".into());
        d.settings.reorder_pattern(2, 1);
        assert!(before.same_for_plan(&d.settings));
        let reloaded = Document::from_svg(&d.to_svg().unwrap(), "Again", None).unwrap();
        assert_eq!(d.settings.gallery, reloaded.settings.gallery);
        let settings = &reloaded.settings;
        assert_eq!(settings.swatches()[0].id, 2);
        assert_eq!(settings.pattern_folders()[0], name);
        assert_eq!(settings.gallery.folder(reloaded.pattern(1).unwrap()), name);
        assert_eq!(before.gallery.folder(d.pattern(1).unwrap()), "Borders");
    }

    #[test]
    fn saved_swatch_edits_preserve_size_and_survive_detaching() {
        let mut d = square();
        let mut line = Pattern {
            id: 0,
            name: "A, b & % / ✿".into(),
            folder: "Borders / Blue, #2".into(),
            lines: vec![vec![(0., 0.), (5., 0.)]],
        };
        let id = d.save_pattern(line.clone()).unwrap();
        line.id = id;
        line.apply(&mut d.shapes[0].params, false);
        assert_eq!(d.shapes[0].params.tile, Some((5., 2.)));
        let mut d = Document::from_svg(&d.to_svg().unwrap(), "Again", None).unwrap();
        assert_eq!(d.pattern(id), Some(&line));
        assert_eq!(d.shapes[0].params.pattern_id, Some(id));
        line.lines[0][1] = (10., 4.);
        d.save_pattern(line).unwrap();
        let p = &d.shapes[0].params;
        assert_eq!(p.motif.as_ref().unwrap()[0][1], (5., 2.));
        assert_eq!(p.tile, Some((5., 2.)));
        let count = d.plan().stitch_count();
        d.delete_pattern(id);
        assert!(d.pattern(id).is_none() && d.shapes[0].params.pattern_id.is_none());
        assert_eq!(count, d.plan().stitch_count());
    }
}
