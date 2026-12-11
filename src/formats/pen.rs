//! Brother PP1 ("Skitch") PEN stitch stream: what the machine receives over
//! Bluetooth.
//!
//! Format and lock-stitch behaviour learned from Respira's PEN encoder
//! (https://github.com/jhbruhn/respira, Apache-2.0, Copyright Jan-Henrik Bruhn),
//! itself modelled on Brother's PesxToPen. Each stitch is 4 bytes: X and Y as
//! little-endian 16-bit absolute coordinates (0.1 mm) shifted left by 3, with
//! flags in the low 3 bits.

use crate::design::Design;
use crate::geom::P;

/// Y flag: move without stitching.
pub const FEED: u16 = 0x01;
/// Y flag: cut thread.
pub const CUT: u16 = 0x02;
/// X flag value: last stitch of a color.
pub const COLOR_END: u16 = 0x03;
/// X flag value: last stitch of the pattern.
pub const DATA_END: u16 = 0x05;

/// Jumps longer than this (units) get lock stitches and a cut, whether or
/// not the plan asked for one. A shorter one is never cut, trimmed in the
/// plan or not: the thread is carried across, as Artspira's converter does
/// (it cuts nothing under 5 mm, the shortest jump Brother's machines trim).
const FEED_LENGTH: f64 = 50.0;
const TARGET_LENGTH: f64 = 8.0;
const MAX_POINTS: usize = 5;
/// How long a lock stitch is, units: 0.7 mm, sewn from the anchor point
/// along the stitching and back. The size and the counts below are what
/// a PP1 gets from Artspira for one of Brother's designs, read from
/// Bluetooth recordings (2026-12-06): the design's own ties (once out
/// and back at each start and end) plus the ones Artspira's converter
/// adds (0.7-0.8 mm: twice after a cut and at the start, once before a
/// change of thread, none before a cut or at the end). (Respira's are eight of 0.4 mm, 0.2 either side
/// of the anchor, everywhere: a size its author came to by trial. On a
/// knit both ends of a stitch that short are in one hole: the knot held
/// nothing, a start came undone when its tail was pulled, and after a
/// cut the thread wasn't caught at all.)
const LOCK_SIZE: f64 = 7.0;
/// Times out and back where a thread starts, or starts again after a cut.
const TIE_IN: usize = 3;
/// Before a cut, and at the end of the design.
const TIE_OFF: usize = 1;
/// Before a change of thread.
const TIE_OFF_COLOR: usize = 2;

/// Input stitch in Respira's representation: absolute position (units),
/// command bits, color block index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InStitch {
    pub x: f64,
    pub y: f64,
    pub cmd: u32,
    pub color: usize,
}

/// Command bits (pyembroidery/pystitch values, as used by Respira).
pub const MOVE: u32 = 0x10;
/// A move the plan cuts the thread for. The Skitch cuts it when it's
/// longer than [`FEED_LENGTH`], and otherwise carries the thread like a
/// [`TIE`].
pub const TRIM: u32 = 0x20;
/// A move the thread's carried over uncut, for snipping by hand (an
/// object's `join=jump`): locked at both ends like a cut. Ours, not
/// Respira's: no design of its makes one.
pub const TIE: u32 = 0x40;
pub const END: u32 = 0x100;

#[derive(Clone, Debug)]
pub struct PenData {
    pub bytes: Vec<u8>,
    /// (min_x, min_y, max_x, max_y) of sewn stitches, units.
    pub bounds: (i32, i32, i32, i32),
    pub stitches: usize,
    /// For each stitch the machine sews (each 4-byte record): how many of
    /// the design's stitches are sewn once it's there. Maps the machine's
    /// progress back onto the design.
    pub design_at: Vec<u32>,
    /// The color blocks, as the machine sews them.
    pub blocks: Vec<PenBlock>,
}

/// One color of a PEN pattern: its records `start..end` and which of the
/// design's blocks (threads) it sews.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PenBlock {
    pub start: usize,
    pub end: usize,
    pub block: usize,
}

impl PenData {
    /// Which color block record `k` is in.
    pub fn block_at(&self, k: usize) -> Option<usize> {
        self.blocks.iter().position(|b| k >= b.start && k < b.end)
    }

    /// The thread (color block) the machine is on at record `k`. While it
    /// waits for a thread change (`changing`), the one to change to: the
    /// thread starting nearest `k`. (A Skitch reports the next thread's
    /// first stitch there; this doesn't depend on which side it reports.)
    pub fn thread_at(&self, k: usize, changing: bool) -> Option<usize> {
        let last = self.blocks.len().checked_sub(1)?;
        if changing && last > 0 {
            return (1..=last).min_by_key(|&b| self.blocks[b].start.abs_diff(k));
        }
        Some(
            self.block_at(k)
                .unwrap_or(if k >= self.stitches { last } else { 0 }),
        )
    }
}

/// Flatten a design into Respira-style input stitches: each run after the
/// first starts with a MOVE to its first point (with TRIM if the plan cuts there).
pub fn stitches(d: &Design) -> Vec<InStitch> {
    stitches_counted(d).0
}

/// [`stitches`], with how many of the design's stitches each one has
/// reached (counting the repeats it drops).
fn stitches_counted(d: &Design) -> (Vec<InStitch>, Vec<u32>) {
    // A stitch planned at least this long (the usual shortest) isn't made
    // shorter by rounding: the Skitch breaks its thread on runs of short
    // stitches.
    let keep = crate::document::DEFAULT_MIN_STITCH_MM * 10.0;
    // (The last stitch's place before rounding.)
    let mut last_raw: Option<P> = None;
    let mut out: Vec<InStitch> = Vec::new();
    let mut count: Vec<u32> = Vec::new();
    let mut seen = 0u32;
    for (bi, blk) in d.blocks.iter().enumerate() {
        for (ri, run) in blk.runs.iter().enumerate() {
            let first_i = run.pts.iter().position(|p| p.x.is_finite() && p.y.is_finite());
            let Some(first_i) = first_i else {
                seen += run.pts.len() as u32;
                continue;
            };
            seen += first_i as u32;
            let first = run.pts[first_i];
            let mut rest = &run.pts[first_i..];
            if !out.is_empty() {
                let mut cmd = if ri > 0 && run.trim_before {
                    MOVE | TRIM
                } else if ri > 0 && !d.stitch_shapes.is_empty() {
                    MOVE | TIE
                } else {
                    MOVE
                };
                // The run before came to a move and nothing else (a speck
                // whose points round to one spot): drop it. The encoder
                // ends a thread, and the data, on a stitch; after a lone
                // long move it would write neither.
                if let Some(prev) = out.pop_if(|s| s.cmd & MOVE != 0) {
                    cmd |= prev.cmd & (TRIM | TIE);
                    count.pop();
                }
                out.push(InStitch {
                    x: first.x.round(),
                    y: first.y.round(),
                    cmd,
                    color: bi,
                });
                last_raw = Some(first);
                seen += 1;
                count.push(seen);
                rest = &run.pts[first_i + 1..];
            }
            for q in rest {
                seen += 1;
                if !q.x.is_finite() || !q.y.is_finite() {
                    continue;
                }
                let (mut x, mut y) = (q.x.round(), q.y.round());
                if let (Some(s), Some(r)) = (out.last(), last_raw) {
                    let k = super::round_keeping(P::new(s.x, s.y), r, P::new(x, y), *q, keep);
                    (x, y) = (k.x, k.y);
                }
                // Respira drops exact repeats of the previous position.
                if out.last().is_some_and(|s| s.x == x && s.y == y) {
                    if let Some(c) = count.last_mut() {
                        *c = seen;
                    }
                    continue;
                }
                out.push(InStitch {
                    x,
                    y,
                    cmd: 0,
                    color: bi,
                });
                last_raw = Some(*q);
                count.push(seen);
            }
        }
    }
    // Likewise a move the design ends on.
    if out.pop_if(|s| s.cmd & MOVE != 0).is_some() {
        count.pop();
        if let Some(c) = count.last_mut() {
            *c = seen;
        }
    }
    (out, count)
}

/// JS `Math.round` (ties toward +∞), so coordinates match Respira bit for bit.
fn js_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// Direction (magnitude 8) from stitch `i` toward up to 5 nearby non-MOVE stitches.
fn lock_direction(ss: &[InStitch], i: usize, ahead: bool) -> (f64, f64) {
    let (mut ax, mut ay) = (0.0f64, 0.0f64);
    let (mut best_len, mut bx, mut by) = (0.0f64, 0.0f64, 0.0f64);
    let max_iter = if ahead {
        MAX_POINTS.min(ss.len() - i - 1)
    } else {
        MAX_POINTS.min(i)
    };
    let (cx, cy) = (js_round(ss[i].x) as f64, js_round(ss[i].y) as f64);
    for k in 0..max_iter {
        let idx = if ahead { i + k + 1 } else { i - k - 1 };
        let s = ss[idx];
        if s.cmd & MOVE != 0 {
            continue;
        }
        ax += js_round(s.x) as f64 - cx;
        ay += js_round(s.y) as f64 - cy;
        let len = (ax * ax + ay * ay).sqrt();
        if len > best_len {
            best_len = len;
            bx = ax;
            by = ay;
        }
        if len >= TARGET_LENGTH {
            return (ax * 8.0 / len, ay * 8.0 / len);
        }
    }
    if best_len > 0.1 {
        return (bx * 8.0 / best_len, by * 8.0 / best_len);
    }
    let m = 8.0 / 2f64.sqrt();
    (m, m)
}

fn push(out: &mut Vec<u8>, x: i32, y: i32, xflag: u16, yflag: u16) {
    // 13-bit signed coordinate range (-409.6..409.5 mm) so out-of-range
    // coordinates clamp rather than wrapping modulo 819.2 mm.
    let x = x.clamp(-4096, 4095);
    let y = y.clamp(-4096, 4095);
    let xe = (((x << 3) & 0xFFFF) as u16 & 0xFFF8) | xflag;
    let ye = ((y << 3) & 0xFFFF) as u16 | yflag;
    out.extend_from_slice(&xe.to_le_bytes());
    out.extend_from_slice(&ye.to_le_bytes());
}

/// Lock stitches at (x, y): out along `dir` and back, `times` over,
/// ending on the point itself (the stitching goes on from there, over
/// them). `end` is the X flag of the last one: Artspira marks the end of
/// a thread, and of the design, on the tie-off's last stitch.
fn locks(out: &mut Vec<u8>, x: i32, y: i32, dir: (f64, f64), times: usize, end: u16) {
    let (dx, dy) = (dir.0 * LOCK_SIZE / 8.0, dir.1 * LOCK_SIZE / 8.0);
    for i in 0..times * 2 {
        let s = if i % 2 == 0 { 1.0 } else { 0.0 };
        push(
            out,
            js_round(x as f64 + dx * s),
            js_round(y as f64 + dy * s),
            if i + 1 == times * 2 { end } else { 0 },
            0,
        );
    }
}

/// Encode a design for the Skitch.
pub fn encode(d: &Design) -> PenData {
    let (ss, count) = stitches_counted(d);
    let mut pen = encode_stitches(&ss);
    // `design_at` holds input indices so far: through to design stitches.
    for v in &mut pen.design_at {
        *v = count.get(*v as usize).copied().unwrap_or(0);
    }
    pen
}

/// Port of Respira's `encodeStitchesToPen`, kept structurally identical.
/// The output differs from it in two things: a short move the plan trims
/// (or ties) is locked at both ends, and carried across uncut; and the
/// lock stitches, and the records round a change of thread and the end,
/// are as Artspira sends them (see [`LOCK_SIZE`]).
pub fn encode_stitches(ss: &[InStitch]) -> PenData {
    let mut out = Vec::with_capacity(ss.len() * 4 + 256);
    // Per record: the input stitch it came from, and its color.
    let mut src: Vec<(u32, usize)> = Vec::with_capacity(ss.len() + 64);
    let mut tag = |out: &Vec<u8>, i: usize, color: usize| {
        while src.len() < out.len() / 4 {
            src.push((i as u32, color));
        }
    };
    let (mut minx, mut miny, mut maxx, mut maxy) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let (mut px, mut py) = (0i32, 0i32);
    let mut i = 0usize;
    while i < ss.len() {
        let s = ss[i];
        let (x, y) = (js_round(s.x), js_round(s.y));
        let cmd = s.cmd;
        let color = s.color;
        if cmd & MOVE == 0 {
            minx = minx.min(x);
            maxx = maxx.max(x);
            miny = miny.min(y);
            maxy = maxy.max(y);
        }
        let first = i == 0;

        if cmd & MOVE != 0 {
            let dist = ((f64::from(x) - f64::from(px)).powi(2) + (f64::from(y) - f64::from(py)).powi(2)).sqrt();
            // A long jump is cut, locked on both sides.
            if !first && dist > FEED_LENGTH {
                locks(&mut out, px, py, lock_direction(ss, i - 1, false), TIE_OFF, 0);
                tag(&out, i.saturating_sub(1), color);
                push(&mut out, x, y, 0, FEED | CUT);
                locks(&mut out, x, y, lock_direction(ss, i, true), TIE_IN, 0);
                tag(&out, i, color);
                px = x;
                py = y;
                i += 1;
                continue;
            }
            // A short move the plan trims, or leaves uncut on purpose: the
            // thread is carried across, locked at both ends so it can be
            // snipped. (Here we leave Respira, which cuts a short trimmed
            // move bare: the loose tail then pulls back up as the next
            // area starts and shreds at the needle bar guide. Artspira's
            // own converter has no cut to make there: it cuts long jumps
            // only, and a thread cut and started again within a few
            // millimetres is one more start for the machine to miss.)
            if !first && cmd & (TIE | TRIM) != 0 {
                locks(&mut out, px, py, lock_direction(ss, i - 1, false), TIE_OFF, 0);
                tag(&out, i.saturating_sub(1), color);
                push(&mut out, x, y, 0, FEED);
                locks(&mut out, x, y, lock_direction(ss, i, true), TIE_IN, 0);
                tag(&out, i, color);
                px = x;
                py = y;
                i += 1;
                continue;
            }
        }

        let mut yflag = 0;
        if cmd & MOVE != 0 {
            yflag |= FEED;
        }
        if cmd & TRIM != 0 {
            yflag |= CUT;
        }
        let last = i == ss.len() - 1 || cmd & END != 0;
        let next = ss.get(i + 1);
        let color_change = !last && next.is_some_and(|n| n.color != color);
        push(&mut out, x, y, 0, yflag);
        px = x;
        py = y;

        if first {
            locks(&mut out, x, y, lock_direction(ss, i, true), TIE_IN, 0);
        }
        if last {
            // (Respira ends on the last stitch, untied.)
            locks(&mut out, x, y, lock_direction(ss, i, false), TIE_OFF, DATA_END);
        }
        tag(&out, i, color);

        if color_change {
            let n = *next.unwrap();
            let (nx, ny) = (js_round(n.x), js_round(n.y));
            let next_is_jump = n.cmd & MOVE != 0;
            // Back over what was sewn, the thread's end marked on the
            // tie-off's last stitch; then the move to the next thread's
            // start, cut when it's a long one. (Respira ties off toward
            // the next thread's first stitch, adds a record for the end
            // with a cut on it, and never cuts on the move.)
            locks(&mut out, x, y, lock_direction(ss, i, false), TIE_OFF_COLOR, COLOR_END);
            tag(&out, i, color);
            if next_is_jump {
                i += 1;
            }
            if nx != x || ny != y {
                let far = ((f64::from(nx) - f64::from(x)).powi(2) + (f64::from(ny) - f64::from(y)).powi(2)).sqrt()
                    > FEED_LENGTH;
                push(&mut out, nx, ny, 0, if far { FEED | CUT } else { FEED });
            }
            // Mirrors Respira: `i` was already advanced past the jump, so this
            // looks one stitch further ahead than the jump target. Harmless (it
            // only picks the tie-in direction), and it keeps the output identical.
            let next_idx = if next_is_jump { i + 2 } else { i + 1 };
            let dir_idx = if next_idx < ss.len() { next_idx } else { i };
            locks(&mut out, nx, ny, lock_direction(ss, dir_idx, true), TIE_IN, 0);
            tag(&out, i, n.color);
            px = nx;
            py = ny;
        }
        if cmd & END != 0 {
            break;
        }
        i += 1;
    }
    let bounds = if minx == i32::MAX {
        (0, 0, 0, 0)
    } else {
        (minx, miny, maxx, maxy)
    };
    tag(&out, ss.len().saturating_sub(1), 0);
    // Input index → stitches of it reached (one per input stitch here;
    // `encode` maps them through to the design's own count).
    let design_at = src.iter().map(|&(i, _)| i).collect();
    let mut blocks: Vec<PenBlock> = Vec::new();
    for (k, &(_, c)) in src.iter().enumerate() {
        match blocks.last_mut() {
            Some(b) if b.block == c => b.end = k + 1,
            _ => blocks.push(PenBlock {
                start: k,
                end: k + 1,
                block: c,
            }),
        }
    }
    PenData {
        stitches: out.len() / 4,
        bytes: out,
        bounds,
        design_at,
        blocks,
    }
}

/// Decode PEN bytes back into (x, y, x_flags, y_flags), for tests and inspection.
pub fn decode(bytes: &[u8]) -> Vec<(i32, i32, u16, u16)> {
    bytes
        .chunks_exact(4)
        .map(|c| {
            let x = u16::from_le_bytes([c[0], c[1]]);
            let y = u16::from_le_bytes([c[2], c[3]]);
            ((x as i16 >> 3) as i32, (y as i16 >> 3) as i32, x & 7, y & 7)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{Block, Run};
    use crate::geom::P;

    fn st(x: f64, y: f64, cmd: u32, color: usize) -> InStitch {
        InStitch { x, y, cmd, color }
    }

    /// Expected output worked out by hand: Respira's encodeStitchesToPen,
    /// with the lock stitches and end marks Artspira sends (0.7 mm out
    /// along the stitching and back: three times at a start, twice
    /// before a change of thread, once at the end).
    #[test]
    fn matches_hand_computed_sequence() {
        let input = [
            st(0.0, 0.0, 0, 0),
            st(10.0, 0.0, 0, 0),
            st(20.0, 0.0, 0, 0),
            st(20.0, 10.0, 0, 1),
        ];
        let got = decode(&encode_stitches(&input).bytes);
        let mut want: Vec<(i32, i32, u16, u16)> = vec![(0, 0, 0, 0)];
        // Tie-in at the start, pointing toward the next stitch (+x).
        for _ in 0..3 {
            want.extend([(7, 0, 0, 0), (0, 0, 0, 0)]);
        }
        want.push((10, 0, 0, 0));
        want.push((20, 0, 0, 0));
        // Color change: tie-off back over what was sewn (-x), its last
        // stitch the thread's end; a short move, so no cut; tie-in.
        want.extend([(13, 0, 0, 0), (20, 0, 0, 0), (13, 0, 0, 0)]);
        want.push((20, 0, COLOR_END, 0));
        want.push((20, 10, 0, FEED));
        // Nothing ahead to aim at: diagonal fallback (4.95 each way).
        for _ in 0..3 {
            want.extend([(25, 15, 0, 0), (20, 10, 0, 0)]);
        }
        want.push((20, 10, 0, 0));
        // Tie-off at the end, back the way it came.
        want.extend([(20, 3, 0, 0), (20, 10, DATA_END, 0)]);
        assert_eq!(got, want);
    }

    /// A thread that starts more than 5 mm from where the last one ended
    /// is cut on the way there, as Artspira does.
    #[test]
    fn a_long_move_to_the_next_thread_is_cut() {
        let input = [
            st(0.0, 0.0, 0, 0),
            st(10.0, 0.0, 0, 0),
            st(100.0, 0.0, MOVE, 1),
            st(110.0, 0.0, 0, 1),
        ];
        let got = decode(&encode_stitches(&input).bytes);
        let k = got.iter().position(|s| s.2 == COLOR_END).unwrap();
        assert_eq!(got[k], (10, 0, COLOR_END, 0));
        assert_eq!(got[k + 1], (100, 0, 0, FEED | CUT));
        assert_eq!(got.last().unwrap(), &(110, 0, DATA_END, 0));
    }

    #[test]
    fn a_long_jump_is_cut_and_a_short_trim_carried_both_locked_at_each_end() {
        let input = [
            st(0.0, 0.0, 0, 0),
            st(10.0, 0.0, 0, 0),
            st(100.0, 0.0, MOVE, 0), // 9 mm jump: tie-off, cut, tie-in
            st(110.0, 0.0, 0, 0),
            st(120.0, 0.0, MOVE | TRIM, 0), // 1 mm trimmed move: carried, not cut
            st(130.0, 0.0, 0, 0),
            st(190.0, 0.0, MOVE | TRIM, 0), // 6 mm trimmed move: cut
            st(200.0, 0.0, 0, 0),
        ];
        let got = decode(&encode_stitches(&input).bytes);
        let cuts: Vec<_> = got.iter().filter(|s| s.3 & CUT != 0).collect();
        assert_eq!(
            cuts,
            vec![&(100, 0, 0, FEED | CUT), &(190, 0, 0, FEED | CUT)]
        );
        // The short one is a feed with the thread in.
        assert!(got.contains(&(120, 0, 0, FEED)));
        // 1 + 6 (start) + 1, three times 2 (tie-off) + 1 (move) + 6
        // (tie-in) + 1, and 2 (tie-off at the end).
        assert_eq!(got.len(), 40);
        assert_eq!(got.last().unwrap(), &(200, 0, DATA_END, 0));
        // Round each move: two stitches where the thread ends (0.7 mm
        // back along what was sewn, and to the end again), six where
        // it starts again (0.7 mm on, and back, three times).
        for k in (0..got.len()).filter(|&k| got[k].3 & FEED != 0) {
            let (from, to) = (got[k - 3], got[k]);
            for (j, s) in got[k - 2..k].iter().enumerate() {
                let dx = if j % 2 == 0 { -7 } else { 0 };
                assert_eq!(*s, (from.0 + dx, from.1, 0, 0), "tie-off at {k}");
            }
            for (j, s) in got[k + 1..k + 7].iter().enumerate() {
                let dx = if j % 2 == 0 { 7 } else { 0 };
                assert_eq!(*s, (to.0 + dx, to.1, 0, 0), "tie-in at {k}");
            }
        }
    }

    /// Artspira's rule is "longer than 5 mm": a trim of just 5 mm is carried.
    #[test]
    fn a_trim_of_five_millimetres_is_carried_and_a_hair_more_is_cut() {
        let cuts = |hop: f64| {
            let input = [
                st(0.0, 0.0, 0, 0),
                st(10.0, 0.0, 0, 0),
                st(10.0 + hop, 0.0, MOVE | TRIM, 0),
                st(20.0 + hop, 0.0, 0, 0),
            ];
            decode(&encode_stitches(&input).bytes)
                .iter()
                .filter(|s| s.3 & CUT != 0)
                .count()
        };
        assert_eq!(cuts(50.0), 0);
        assert_eq!(cuts(51.0), 1);
    }

    #[test]
    fn a_short_move_the_plan_does_not_trim_is_not_cut() {
        let input = [
            st(0.0, 0.0, 0, 0),
            st(10.0, 0.0, 0, 0),
            st(40.0, 0.0, MOVE, 0), // 3 mm, no trim: carried across
            st(50.0, 0.0, 0, 0),
        ];
        let got = decode(&encode_stitches(&input).bytes);
        assert!(got.iter().all(|s| s.3 & CUT == 0));
        // 1 + 6 (start) + 1 + 1 (feed) + 1 + 2 (end)
        assert_eq!(got.len(), 12);
        assert_eq!(got[8], (40, 0, 0, FEED));
    }

    #[test]
    fn negative_coordinates_wrap_like_js() {
        let got = decode(&encode_stitches(&[st(-37.0, -1.0, 0, 0), st(-20.0, -1.0, 0, 0)]).bytes);
        assert_eq!(got[0], (-37, -1, 0, 0));
        assert_eq!(got.last().unwrap(), &(-20, -1, DATA_END, 0));
    }

    /// A run that comes to one point is only a move: the stream must still
    /// end each thread and the data.
    #[test]
    fn a_speck_far_away_doesnt_swallow_the_end_markers() {
        let line = |x: f64, y: f64| Run {
            pts: vec![P::new(x, y), P::new(x + 20.0, y)],
            trim_before: false,
        };
        let speck = |x: f64, y: f64| Run {
            pts: vec![P::new(x, y), P::new(x + 0.2, y)],
            trim_before: true,
        };
        let block = |runs: Vec<Run>| Block {
            color: [0, 0, 0],
            runs,
        };
        let d = Design {
            name: "t".into(),
            blocks: vec![
                block(vec![line(0.0, 0.0), speck(300.0, 0.0)]),
                block(vec![line(0.0, 100.0), speck(300.0, 100.0)]),
            ],
            ..Design::default()
        };
        let pen = encode(&d);
        let dec = decode(&pen.bytes);
        assert_eq!(dec.iter().filter(|x| x.2 == COLOR_END).count(), 1);
        assert_eq!(dec.last().unwrap().2, DATA_END);
        assert_eq!(pen.blocks.len(), 2);
        assert_eq!(*pen.design_at.last().unwrap() as usize, d.stitch_count());
    }

    #[test]
    fn design_flattening_marks_trims_and_colors() {
        let d = Design {
            name: "t".into(),
            blocks: vec![
                Block {
                    color: [255, 0, 0],
                    runs: vec![
                        Run {
                            pts: vec![P::new(-100.0, 0.0), P::new(-80.0, 0.0), P::new(-60.0, 5.0)],
                            trim_before: false,
                        },
                        Run {
                            pts: vec![P::new(40.0, 40.0), P::new(60.0, 40.0)],
                            trim_before: true,
                        },
                    ],
                },
                Block {
                    color: [0, 0, 255],
                    runs: vec![Run {
                        pts: vec![P::new(0.0, -50.0), P::new(20.0, -50.0)],
                        trim_before: false,
                    }],
                },
            ],
            ..Design::default()
        };
        let s = stitches(&d);
        assert_eq!(s[3], st(40.0, 40.0, MOVE | TRIM, 0));
        assert_eq!(s[5], st(0.0, -50.0, MOVE, 1));
        let pen = encode(&d);
        assert_eq!(pen.bounds, (-100, -50, 60, 40));
        let dec = decode(&pen.bytes);
        assert_eq!(dec.iter().filter(|x| x.2 == COLOR_END).count(), 1);
        assert_eq!(dec.iter().filter(|x| x.2 == DATA_END).count(), 1);
        // Every record maps back onto the design, never going backwards,
        // reaching all of it at the end.
        assert_eq!(pen.design_at.len(), dec.len());
        assert!(pen.design_at.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(*pen.design_at.last().unwrap() as usize, d.stitch_count());
        // Two colors: the first ends with its COLOR_END record.
        assert_eq!(pen.blocks.len(), 2);
        assert_eq!((pen.blocks[0].block, pen.blocks[1].block), (0, 1));
        assert_eq!(dec[pen.blocks[0].end - 1].2, COLOR_END);
        assert_eq!(pen.blocks[1].end, dec.len());
        assert_eq!(pen.block_at(pen.blocks[1].start), Some(1));
        // Waiting for a thread change on either side of the boundary: the
        // next thread either way.
        let b1 = pen.blocks[1].start;
        assert_eq!(pen.thread_at(b1, true), Some(1));
        assert_eq!(pen.thread_at(b1 - 1, true), Some(1));
        assert_eq!(pen.thread_at(b1 - 1, false), Some(0));
    }

    #[test]
    fn coordinates_clamp_to_13_bit() {
        // Coordinates outside 13-bit signed range clamp instead of wrapping signs.
        let extreme = [st(5000.0, -5000.0, 0, 0), st(5010.0, -5000.0, 0, 0)];
        let dec = decode(&encode_stitches(&extreme).bytes);
        assert_eq!((dec[0].0, dec[0].1), (4095, -4096));
    }
}
