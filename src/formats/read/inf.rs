//! BERNINA thread charts beside EXP machine files.

use super::{FileThread, StitchBlock};
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};

// A typical record is 20–40 bytes. A neighboring INF may also be an
// unrelated system file. Only read small regular files.
const MAX_INF: u64 = 4 << 20;

/// The optional chart and its metadata, also used to date Browse previews.
pub fn exp_companion(path: &Path) -> Option<(PathBuf, Metadata)> {
    if !path.extension()?.eq_ignore_ascii_case("exp") {
        return None;
    }
    for ext in ["inf", "INF"] {
        let chart = path.with_extension(ext);
        if let Ok(meta) = chart.symlink_metadata() {
            return (meta.is_file() && meta.len() <= MAX_INF).then_some((chart, meta));
        }
    }
    None
}

pub(super) fn apply(path: &Path, blocks: &mut [StitchBlock]) {
    let Some((chart, _)) = exp_companion(path) else {
        return;
    };
    let Ok(file) = File::open(chart) else { return };
    let mut bytes = Vec::new();
    if file.take(MAX_INF + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > MAX_INF {
        return;
    }
    let Some(records) = crate::formats::more::inf_records(&bytes) else {
        return;
    };
    // A stale or incomplete chart could shift all later assignments.
    if records.len() != blocks.len() {
        return;
    }
    // ZigZag numbers records from zero, ArtLink from one. Both list them
    // in sewing order. The needle field is not an index into this list.
    for (block, record) in blocks.iter_mut().zip(records) {
        block.color.copy_from_slice(&record[4..7]);
        block.given = true;
        // Names go on every run of this thread in the SVG. Ignore
        // implausibly long labels while keeping the color.
        if record.len() > 1024 {
            continue;
        }
        let mut fields = record[9..].split(|&c| c == 0);
        let brand = String::from_utf8_lossy(fields.next().unwrap());
        let name = String::from_utf8_lossy(fields.next().unwrap());
        // ZigZag's synthetic "Color N / Unknown" gives no thread name.
        if name != "Unknown" {
            block.thread = FileThread::new(&brand, "", "", &name);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::design::{Block, Design, Run};
    use crate::document::{Document, Placement};
    use crate::formats::{
        dst, more,
        read::{import_svg, read_stitch_file, read_stitch_file_at},
    };
    use crate::geom::P;
    use std::fs;

    fn sections(count: usize) -> Design {
        Design {
            blocks: (0..count)
                .map(|i| {
                    let x = i as f64 * 30.;
                    Block {
                        color: [i as u8, 52, 120],
                        runs: vec![Run {
                            pts: vec![P::new(x, 0.), P::new(x + 10., 10.)],
                            trim_before: true,
                        }],
                    }
                })
                .collect(),
            ..Default::default()
        }
    }

    /// Without a chart, an apparent match between two threads used to
    /// regroup unrelated objects. Test the actual plan as well as decoding.
    #[test]
    fn missing_colors_do_not_merge_exp_or_dst_sections() {
        for count in [8, 9, 16, 17, 27, 257] {
            let d = sections(count);
            for (ext, data) in [("exp", more::write_exp(&d)), ("dst", dst::write_dst(&d))] {
                let f = read_stitch_file(&data, ext).unwrap();
                let colors: Vec<_> = f.blocks.iter().map(|b| b.color).collect();
                let distinct: std::collections::HashSet<_> = colors.iter().collect();
                assert_eq!(distinct.len(), count, "{ext}");
                assert!(f.blocks.iter().all(|b| !b.given));
                let svg = import_svg(&f, ext, None);
                let doc = Document::from_svg(&svg, "test", None).unwrap();
                assert!(doc.colors_missing_from_file());
                let plan = doc.plan();
                let planned: Vec<_> = plan.blocks.iter().map(|b| b.color).collect();
                assert_eq!(planned, colors, "{ext}: {count} sections");
                let out = crate::formats::write_format(&plan, ext).unwrap();
                assert_eq!(read_stitch_file(&out, ext).unwrap().blocks.len(), count);
            }
        }
    }

    #[test]
    fn partial_dst_chart_reserves_its_real_colors() {
        let mut data = dst::write_dst(&sections(3));
        let header = b"TC:#1e1e1e,Black\r";
        data[..header.len()].copy_from_slice(header);
        let f = read_stitch_file(&data, "dst").unwrap();
        assert!(f.blocks[0].given);
        assert_eq!(f.blocks[0].color, [30, 30, 30]);
        assert!(!f.blocks[1].given);
        assert_ne!(f.blocks[1].color, f.blocks[0].color);
    }

    #[test]
    fn exp_opens_and_places_with_its_own_chart() {
        let dir = std::env::temp_dir().join(format!("zigzag-inf-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.EXP");
        let chart = path.with_extension("INF");
        let mut d = sections(27);
        // Like the reported file, sections 7 and 16 use the same thread.
        // Also exercise a stop with no change of thread.
        d.blocks[15].color = d.blocks[6].color;
        d.blocks[21].color = d.blocks[20].color;
        let bytes = more::write_exp(&d);
        let inf = more::write_inf(&d);
        fs::write(&path, &bytes).unwrap();
        fs::write(&chart, &inf).unwrap();
        let mut opened = Document::open(&path).unwrap();
        let mut placed = Document::empty();
        placed.place_file(&path, Placement::default()).unwrap();
        let colors = |design: &Design| design.blocks.iter().map(|b| b.color).collect::<Vec<_>>();
        for (action, doc) in [("open", &mut opened), ("place", &mut placed)] {
            assert_eq!(colors(&doc.plan()), colors(&d), "{action}");
            let saved = doc.to_svg().unwrap();
            let reopened = Document::from_svg(&saved, "saved", None).unwrap();
            assert_eq!(
                colors(&reopened.plan()),
                colors(&d),
                "reopen after {action}"
            );
            assert!(!doc.colors_missing_from_file());
            assert!(doc.file_threads().is_empty());
            doc.shapes[26].color = [0, 0, 0];
            assert_eq!(doc.restore_original_colors(), 1);
            assert_eq!(doc.shapes[26].color, d.blocks[26].color);
        }
        // An unrelated INF, a truncated chart or the wrong number of
        // threads should never partially recolor the design.
        let short = more::write_inf(&Design {
            blocks: d.blocks[..26].to_vec(),
            ..Default::default()
        });
        for invalid in [&b"[autorun]"[..], &inf[..inf.len() - 1], &short] {
            fs::write(&chart, invalid).unwrap();
            let f = read_stitch_file_at(&bytes, &path).unwrap();
            assert_eq!(f.blocks.len(), 27);
            assert!(f.blocks.iter().all(|b| !b.given));
        }
        fs::remove_file(chart).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn artlink_counts_the_length_field_and_numbers_from_one() {
        let path = std::env::temp_dir().join(format!("zigzag-artlink-{}.exp", std::process::id()));
        let inf = b"\0\0\0\x01\0\0\0\x08\0\0\0\x1e\0\0\0\x01\0\x16\0\x01\x28\x16\x6f\0\x01BERNINA\0Blue\0";
        fs::write(path.with_extension("inf"), inf).unwrap();
        let file = read_stitch_file_at(&[1, 1], &path).unwrap();
        fs::remove_file(path.with_extension("inf")).unwrap();
        assert_eq!(file.blocks[0].color, [40, 22, 111]);
        let thread = file.blocks[0].thread.as_ref().unwrap();
        assert_eq!((&*thread.brand, &*thread.name), ("BERNINA", "Blue"));
        assert!(!more::is_own_inf(inf));
    }
}
