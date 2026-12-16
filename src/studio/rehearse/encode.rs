//! Experimental HSING12 for rehearsal and explicit test transfers. The
//! thumbnail is empty, labels are RGB, jumps separate runs, and no cut
//! commands are inferred. Coordinates in this stream point up.
use anyhow::{Result, ensure};
use zigzag::{
    design::{Block, Design, Run},
    formats::{ExportOptions, Op, StreamOptions, commands, read::read_stitch_file},
    geom::P,
    machine::mypatterns::MAX_BYTES,
};

/// The longest stitch one record holds, 0.1 mm.
const MAX_STEP: f64 = 127.;

/// `d` as the commands of a machine file: tie-ins and tie-offs, whole
/// units, and no stitch too long for a record.
pub(super) fn as_sewn(d: &Design, options: &ExportOptions) -> Design {
    // A block with nothing in it would get ties of its own.
    let sewn = |k: &usize| d.blocks[*k].runs.iter().any(|r| !r.pts.is_empty());
    let kept: Vec<usize> = (0..d.blocks.len()).filter(sewn).collect();
    let d = &Design {
        name: d.name.clone(),
        blocks: kept.iter().map(|&k| d.blocks[k].clone()).collect(),
        // (Which jumps are tied off before rests on these being here.)
        stitch_shapes: kept.iter().filter_map(|&k| d.stitch_shapes.get(k).cloned()).collect(),
        ..Default::default()
    };
    let mut blocks: Vec<Block> = Vec::new();
    let mut colors = d.blocks.iter().map(|b| b.color);
    let mut color = colors.next().unwrap_or_default();
    let (mut fresh, mut moved, mut cut) = (true, true, false);
    for c in commands(d, &StreamOptions::new(options, MAX_STEP)) {
        match c.op {
            Op::Jump => moved = true,
            Op::Trim => (moved, cut) = (true, true),
            Op::ColorChange => {
                color = colors.next().unwrap_or(color);
                (fresh, moved, cut) = (true, true, false);
            }
            Op::Stitch => {
                if std::mem::take(&mut fresh) {
                    blocks.push(Block { color, runs: Vec::new() });
                }
                let runs = &mut blocks.last_mut().unwrap().runs;
                if std::mem::take(&mut moved) {
                    runs.push(Run { pts: Vec::new(), trim_before: std::mem::take(&mut cut) });
                }
                runs.last_mut().unwrap().pts.push(P::new(c.x, c.y));
            }
            Op::End => break,
        }
    }
    Design { name: d.name.clone(), blocks, ..Default::default() }
}

#[derive(Default)]
struct Records {
    bytes: Vec<u8>,
    count: u32,
    sum: u16,
}
impl Records {
    fn push(&mut self, op: u8, x: i32, y: i32) -> Result<()> {
        ensure!(self.bytes.len() < MAX_BYTES, "HSING12 > 1 MiB");
        let x = i8::try_from(x)? as u8;
        let y = i8::try_from(y)? as u8;
        let record = [op, (x & 0x55) | (y & 0xaa), (y & 0x55) | (x & 0xaa)];
        self.bytes.extend(record);
        self.count += 1;
        self.sum += record.into_iter().map(u16::from).sum::<u16>();
        if self.count.is_multiple_of(84) || op == 0x80 {
            self.bytes.push(0x10);
            self.bytes.extend(self.sum.to_le_bytes());
            self.sum = 0;
        }
        Ok(())
    }
}

fn word(h: &mut [u8], i: usize, n: i16) {
    h[i..i + 2].copy_from_slice(&n.to_le_bytes());
}
fn field(h: &mut [u8], i: usize, n: usize) {
    h[i..i + 4].copy_from_slice(&(n as u32).to_le_bytes());
}
fn xy(p: P) -> (i32, i32) {
    (p.x.round() as i32, -p.y.round() as i32)
}

pub(super) fn zhs(d: &Design, hoop: (f64, f64)) -> Result<Vec<u8>> {
    ensure!((1..=255).contains(&d.blocks.len()), "HSING12: 1–255 blocks");
    let mut colors = Vec::new();
    for b in &d.blocks {
        if !colors.contains(&b.color) {
            colors.push(b.color);
        }
    }
    ensure!(colors.len() <= 128, "HSING12: ≤128 colors");
    let palette = 114 + 20 * d.blocks.len();
    let mut file = vec![0; palette];
    file[..7].copy_from_slice(b"HSING12");
    file[40..44].copy_from_slice(b"0000");
    word(&mut file, 44, (hoop.0 * 10.).round() as i16);
    word(&mut file, 46, (hoop.1 * 10.).round() as i16);
    file[101] = d.blocks.len() as u8;
    let bounds = d.bounds();
    for (i, v) in [
        (28, bounds.max.x),
        (30, bounds.min.x),
        (34, -bounds.min.y),
        (36, -bounds.max.y),
    ] {
        ensure!(v.is_finite() && v.abs() < 32767., "invalid HSING12 bounds");
        word(&mut file, i, v.round() as i16);
    }
    file.push(colors.len() as u8);
    for c in &colors {
        file.extend(c);
    }
    let size = file.len();
    file.extend([0; 2]);
    let mut records = Records::default();
    let (mut x, mut y) = (0, 0);
    let mut last_zero = false;
    for (k, b) in d.blocks.iter().enumerate() {
        let index = colors.iter().position(|c| *c == b.color).unwrap();
        let row = 103 + 20 * k;
        file[row] = index as u8;
        if k > 0 {
            records.push(4, index as i32, 0)?;
        }
        let label = file.len();
        field(&mut file, row + 13, label);
        let [r, g, blue] = b.color;
        file.extend(format!("&$RGB&##{r:02X}{g:02X}{blue:02X}&#{}&%", index + 1).bytes());
        let mut n = 0;
        for run in &b.runs {
            let Some(&first) = run.pts.first() else {
                continue;
            };
            let (tx, ty) = xy(first);
            // Split jumps within the range where both known delta conventions
            // agree. Even coincident runs have an explicit boundary.
            loop {
                let dx = (tx - x).clamp(-62, 62);
                let dy = (ty - y).clamp(-62, 62);
                records.push(1, dx, dy)?;
                x += dx;
                y += dy;
                if (x, y) == (tx, ty) {
                    break;
                }
            }
            if n == 0 {
                word(&mut file, row + 5, x as i16);
                word(&mut file, row + 7, y as i16);
                field(&mut file, row + 9, records.bytes.len() / 3 + 1);
            }
            for &p in &run.pts {
                let (tx, ty) = xy(p);
                last_zero = (tx, ty) == (x, y);
                records.push(2, tx - x, ty - y)?;
                x = tx;
                y = ty;
                n += 1;
            }
        }
        ensure!(n > 0, "empty block");
        field(&mut file, row + 1, n);
    }
    if !last_zero {
        word(&mut file, palette - 11, x as i16);
        word(&mut file, palette - 9, y as i16);
    }
    field(&mut file, palette - 7, records.bytes.len() / 3);
    records.push(0x80, 0, 0)?;
    let labels = file.len() - size - 2;
    word(&mut file, size, labels as i16);
    file.extend([0; 2]);
    let preview = file.len();
    file.extend([0; 5]);
    let start = file.len();
    field(&mut file, 7, records.count as usize);
    field(&mut file, 11, d.stitch_count());
    field(&mut file, 15, start);
    field(&mut file, 19, palette);
    field(&mut file, 23, preview);
    let sum = file[..palette - 3]
        .iter()
        .fold(0u16, |a, &b| a.wrapping_add(b as u16));
    word(&mut file, palette - 3, sum as i16);
    file.extend(records.bytes);
    Ok(file)
}

/// Check every color, run and needle point after reassembly, including
/// rounding to tenths of a millimeter. Do not play a damaged transfer.
pub(super) fn verify(bytes: &[u8], d: &Design) -> Result<()> {
    let decoded = read_stitch_file(bytes, "zhs")?;
    ensure!(
        decoded.notes.is_empty() && decoded.blocks.len() == d.blocks.len(),
        "HSING12 block mismatch"
    );
    for (a, b) in decoded.blocks.iter().zip(&d.blocks) {
        ensure!(
            a.color == b.color && a.runs.len() == b.runs.len(),
            "HSING12 run mismatch"
        );
        for (received, sent) in a.runs.iter().zip(&b.runs) {
            ensure!(
                received
                    .iter()
                    .copied()
                    .map(xy)
                    .eq(sent.pts.iter().copied().map(xy)),
                "HSING12 stitch mismatch"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zigzag::formats::{Lock, LockStyle, write_format_with};

    #[test]
    fn a_transfer_is_tied_off_and_splits_long_stitches_like_a_pes() {
        let run = |y: f64, step: f64| Run {
            pts: (0..6).map(|i| P::new(i as f64 * step, y)).collect(),
            trim_before: true,
        };
        let block = |color, runs| Block { color, runs };
        // An empty first block, a run cut from the one before, a thread change.
        let d = Design {
            blocks: vec![
                block([1; 3], vec![]),
                block([9; 3], vec![run(0., 25.), run(80., 25.)]),
                block([1; 3], vec![]),
                block([200; 3], vec![run(160., 140.)]),
            ],
            ..Default::default()
        };
        for style in [LockStyle::Back, LockStyle::Triangle, LockStyle::None] {
            let options = ExportOptions { lock: Lock::new(style, 0.4, 4), min_stitch: 0. };
            let sewn = as_sewn(&d, &options);
            assert_eq!(sewn.blocks.iter().map(|b| b.color).collect::<Vec<_>>(), [[9; 3], [200; 3]]);
            assert_eq!(sewn.blocks[0].runs.len(), 2);
            let bytes = zhs(&sewn, (120., 180.)).unwrap();
            verify(&bytes, &sewn).unwrap();
            let count = |b: &[u8], ext| {
                let f = read_stitch_file(b, ext).unwrap();
                f.blocks.iter().flat_map(|b| &b.runs).map(Vec::len).sum::<usize>()
            };
            let pes = write_format_with(&Design { blocks: d.blocks[1..2].to_vec(), ..Default::default() }, "pes", &options).unwrap();
            let same = as_sewn(&Design { blocks: d.blocks[1..2].to_vec(), ..Default::default() }, &options);
            // (A PES run starts with the place jumped to, as well.)
            let starts = same.blocks[0].runs.len();
            assert_eq!(count(&pes, "pes"), count(&zhs(&same, (120., 180.)).unwrap(), "zhs") + starts, "{style:?}");
        }
    }
}

#[cfg(test)]
mod review_0123 {
    use super::*;
    use zigzag::document::Document;

    #[test]
    fn zhs_isolated_needle_point_survives_document_import() {
        let source = Design {
            blocks: vec![Block {
                color: [255, 0, 0],
                runs: vec![
                    Run {
                        pts: vec![P::new(0., 0.)],
                        trim_before: true,
                    },
                    Run {
                        pts: vec![P::new(50., 50.), P::new(70., 70.)],
                        trim_before: true,
                    },
                ],
            }],
            ..Default::default()
        };
        let bytes = zhs(&source, (120., 180.)).unwrap();
        verify(&bytes, &source).unwrap();
        let file = read_stitch_file(&bytes, "zhs").unwrap();
        let svg = zigzag::formats::read::to_svg(&file);
        let d = Document::from_svg(&svg, "test", None).unwrap();
        let width = zigzag::svg::shapes_bounds(&d.shapes).width();
        assert!(
            (width - 70.).abs() < 0.01,
            "7 mm design became {} mm",
            width / 10.
        );
        let reopened = Document::from_svg(&d.to_svg().unwrap(), "saved", None).unwrap();
        let plan = reopened.plan();
        assert_eq!(plan.stitch_count(), 3);
        let exported = zhs(&plan, (120., 180.)).unwrap();
        verify(&exported, &plan).unwrap();
        let round_trip = read_stitch_file(&exported, "zhs").unwrap();
        let runs = &round_trip.blocks[0].runs;
        assert_eq!(runs.iter().map(Vec::len).collect::<Vec<_>>(), [1, 2]);
    }
}
