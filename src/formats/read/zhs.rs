//! Zeng Hsing HSING12 (.zhs). Checked against EverSewn's six Hero patch
//! files (www.eversewn.com/blog/2017/8/31/diy-embroidery-patches) and
//! 161 MyPatterns designs and Ricuci 0.4.0 conversions. See also embroidery-converter-kit/docs/ZHS_FORMAT.md.
//! The thumbnail between the thread list and stitches is optional.

use super::{FileThread, StitchBlock, StitchFile};
use crate::geom::{Bounds, P};
use anyhow::{Context, Result, bail, ensure};

const MOVE: u8 = 0x01;
const STITCH: u8 = 0x02;
const CHANGE: u8 = 0x04;
const CHECK: u8 = 0x10;
const END: u8 = 0x80;

// X and Y alternate bits across the two bytes. Color changes use the
// same packing for the next palette index and a zero, without moving.
fn unpack(a: u8, b: u8) -> (u8, u8) {
    ((a & 0x55) | (b & 0xaa), (b & 0x55) | (a & 0xaa))
}

fn delta(a: u8, b: u8, extended: bool) -> P {
    let component = |v: u8| {
        let n = (v as i8) as f64;
        if extended && n.abs() >= 63.0 {
            n + n.signum()
        } else {
            n
        }
    };
    let (x, y) = unpack(a, b);
    P::new(component(x), -component(y))
}

// EverSewn uses signed bytes as they stand, including ±63. Some
// converters (Ricuci) subtract one from the magnitude of long moves.
// Only use that reading if it alone reproduces all four header bounds.
fn extended_deltas(records: &[[u8; 3]], header: &[u8]) -> bool {
    let word = |i: usize| i16::from_le_bytes([header[i], header[i + 1]]) as f64;
    let min = P::new(word(0x1e), -word(0x22));
    let max = P::new(word(0x1c), -word(0x24));
    let matches = |extended| {
        let mut pos = P::default();
        let mut bounds = Bounds::empty();
        for &[op, a, b] in records {
            match op {
                MOVE | STITCH => {
                    pos = pos + delta(a, b, extended);
                    if op == STITCH {
                        bounds.add(pos);
                    }
                }
                END => break,
                _ => {}
            }
        }
        bounds.min == min && bounds.max == max
    };
    !matches(false) && matches(true)
}

fn thread(s: &str) -> Option<FileThread> {
    let mut fields = s.strip_prefix("&$")?.split("&#");
    let chart = fields.next()?;
    let name = fields.next()?;
    let number = fields.next()?;
    FileThread::new(chart, "", number, name)
}

pub(super) fn read(data: &[u8]) -> Result<StitchFile> {
    ensure!(data.starts_with(b"HSING12"), "not an HSING12 ZHS file");
    ensure!(data.len() >= 0x67, "ZHS header is truncated");
    let field = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
    let (start, palette) = (field(0x0f), field(0x13));
    let count = data[0x65] as usize;
    // One 20-byte row per *block*, then 11 bytes including the header sum.
    ensure!(
        count != 0 && palette == 0x67 + 20 * count + 11,
        "invalid ZHS block table"
    );
    let table = data
        .get(palette..start)
        .context("invalid ZHS palette or stitch offset")?;
    let n = *table.first().context("missing ZHS palette")? as usize;
    let colors = table.get(1..1 + 3 * n).context("truncated ZHS palette")?;
    let (colors, _) = colors.as_chunks::<3>();
    let meta = &table[1 + 3 * n..];
    ensure!(meta.len() >= 2, "missing ZHS thread list");
    let bytes = u16::from_le_bytes([meta[0], meta[1]]) as usize;
    let labels = String::from_utf8_lossy(
        meta.get(2..2 + bytes)
            .context("truncated ZHS thread list")?,
    );
    let mut names = labels.split_terminator("&%");

    let mut file = StitchFile::default();
    let stored = u16::from_le_bytes([data[palette - 3], data[palette - 2]]);
    let sum = data[..palette - 3]
        .iter()
        .fold(0u16, |s, &b| s.wrapping_add(b as u16));
    // Some exporters leave this field zero.
    if stored != 0 && sum != stored {
        file.notes
            .push("The ZHS header checksum doesn't match. Check the thread list and size.".into());
    }
    let (rows, _) = data[0x67..palette - 11].as_chunks::<20>();
    for row in rows {
        let color = *colors
            .get(row[0] as usize)
            .context("invalid ZHS thread index")?;
        file.blocks.push(StitchBlock {
            color,
            given: true,
            thread: names.next().and_then(thread),
            ..Default::default()
        });
    }

    let (records, tail) = data[start..].as_chunks::<3>();
    ensure!(tail.is_empty(), "ZHS file ends part way through a record");
    let extended = extended_deltas(records, data);
    let mut pos = P::default();
    let mut jumped = true;
    let mut block = 0;
    let mut stitches = 0;
    let mut elements = 0;
    let mut sum = 0u16;
    let mut group = 0;
    let mut ended = false;
    for (i, &[op, a, b]) in records.iter().enumerate() {
        if op == CHECK {
            ensure!(
                group == 84 || ended,
                "unexpected ZHS checksum at record {}",
                i + 1
            );
            ensure!(
                sum == u16::from_le_bytes([a, b]),
                "bad ZHS checksum at record {}",
                i + 1
            );
            sum = 0;
            group = 0;
            continue;
        }
        ensure!(
            !ended && group < 84,
            "missing ZHS checksum at record {}",
            i + 1
        );
        sum += op as u16 + a as u16 + b as u16;
        group += 1;
        elements += 1;
        match op {
            MOVE | STITCH => {
                pos = pos + delta(a, b, extended);
                if op == MOVE {
                    // A long jump takes several records. It says nothing
                    // about a cut. Only needle penetrations count as points.
                    jumped = true;
                    continue;
                }
                let blk = &mut file.blocks[block];
                if jumped {
                    blk.runs.push(Vec::new());
                    blk.trims.push(false);
                    jumped = false;
                }
                blk.runs.last_mut().unwrap().push(pos);
                stitches += 1;
            }
            CHANGE => {
                block += 1;
                ensure!(
                    block < count && unpack(a, b) == (rows[block][0], 0),
                    "ZHS color change disagrees with the thread list"
                );
                jumped = true;
            }
            END => {
                ensure!(
                    a == 0 && b == 0 && i + 2 == records.len(),
                    "invalid ZHS end record"
                );
                ended = true;
            }
            _ => bail!("unsupported ZHS command {op:#04x} at record {}", i + 1),
        }
    }
    ensure!(
        ended && group == 0,
        "ZHS file is missing its end or final checksum"
    );
    ensure!(block + 1 == count, "missing ZHS color changes");
    ensure!(stitches > 0, "ZHS file has no stitches");
    if elements != field(7) || stitches != field(11) {
        file.notes
            .push("The ZHS record or stitch count differs from the header.".into());
    }
    file.blocks.retain(|b| !b.runs.is_empty());
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Placement};
    use crate::formats::read::read_stitch_file;

    // Three blocks, two threads. Use literal interleaved bytes so the fixture
    // can't accidentally confirm a matching bug in a packer.
    fn sample() -> Vec<u8> {
        let mut data = vec![0; 114 + 3 * 20];
        data[..7].copy_from_slice(b"HSING12");
        data[0x65] = 3;
        data[0x67 + 20] = 1;
        let palette = data.len() as u32;
        data[19..23].copy_from_slice(&palette.to_le_bytes());
        data.extend([2, 200, 0, 1, 5, 80, 30]);
        let labels = b"&$Brand&#Red&#17&%&$Brand&#Green&#34&%&$Brand&#Red&#17&%";
        data.extend((labels.len() as u16).to_le_bytes());
        data.extend(labels);
        let preview = data.len() as u32;
        data[23..27].copy_from_slice(&preview.to_le_bytes());
        data.extend([0x80, 0, 0, 0x10]); // skipped
        let start = data.len() as u32;
        data[15..19].copy_from_slice(&start.to_le_bytes());
        let records = [
            [MOVE, 0x15, 0x2a], // x += 63
            [STITCH, 2, 1],     // y += 3
            [STITCH, 1, 2],
            [MOVE, 0x55, 0xaa], // x -= 1
            [MOVE, 0xaa, 0x55], // y -= 1
            [STITCH, 0, 0],
            [STITCH, 1, 2],
            [CHANGE, 1, 0],
            [STITCH, 0, 1],
            [STITCH, 1, 0],
            [CHANGE, 0, 0],
            [STITCH, 1, 0],
            [STITCH, 0, 1],
            [END, 0, 0],
        ];
        data[7..11].copy_from_slice(&(records.len() as u32).to_le_bytes());
        data[11..15].copy_from_slice(&8u32.to_le_bytes());
        let sum: u16 = records.iter().flatten().map(|&b| b as u16).sum();
        data.extend(records.as_flattened());
        data.push(CHECK);
        data.extend(sum.to_le_bytes());
        data
    }

    #[test]
    fn zhs_opens_with_thread_order_jumps_and_signed_moves() {
        let data = sample();
        let file = read_stitch_file(&data, "ZHS").unwrap();
        assert!(file.opened && file.notes.is_empty());
        let [red, green, again] = &file.blocks[..] else {
            panic!()
        };
        assert_eq!(red.color, [200, 0, 1]);
        assert_eq!(red.color, again.color);
        assert_eq!(green.thread, FileThread::new("Brand", "", "34", "Green"));
        assert_eq!(red.trims, [false, false]);
        assert_eq!(red.runs[0], [P::new(63., -3.), P::new(66., -3.)]);
        assert_eq!(red.runs[1], [P::new(65., -2.), P::new(68., -2.)]);
        assert_eq!(again.runs[0][1], P::new(70., -4.));
        let mut doc = Document::empty();
        let added = doc
            .place_stitch_file(&data, "zhs", "badge", Placement::default())
            .unwrap();
        assert_eq!(added.len(), 4);
    }

    #[test]
    fn zhs_uses_converter_offsets_only_if_all_bounds_confirm_them() {
        let mut data = sample();
        for (offset, value) in [(0x1c, 71i16), (0x1e, 64), (0x22, 4), (0x24, 2)] {
            data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        assert_eq!(read(&data).unwrap().blocks[0].runs[0][0].x, 64.);
        data[0x22] = 5;
        assert_eq!(read(&data).unwrap().blocks[0].runs[0][0].x, 63.);
    }

    #[test]
    fn zhs_rejects_corruption_and_short_input() {
        let data = sample();
        for end in 0..data.len() {
            assert!(
                read(&data[..end]).is_err(),
                "accepted prefix of {end} bytes"
            );
        }
        for i in [0, 15, 18, 19, 0x65, 0x67, 174, 181, data.len() - 1] {
            let mut bad = data.clone();
            bad[i] = 0xff;
            assert!(read(&bad).is_err(), "accepted damage at {i}");
        }
    }
}
