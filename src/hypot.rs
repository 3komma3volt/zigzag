//! `hypot` for the browser. Rust's own on WebAssembly rounds correctly by
//! way of a fused multiply-add, which WebAssembly hasn't got: it's worked
//! out in whole numbers instead, far slower than the rest of the sum, and
//! took most of the time of planning a design with many satin shapes. This
//! one gets the same answer from ordinary sums and products.
//!
//! It takes the place of the symbol every `f64::hypot` calls (Rust's is a
//! weak one), so the libraries get it too and no caller has to know.

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
extern "C" fn hypot(x: f64, y: f64) -> f64 {
    rounded(x, y)
}

/// 2 to the `n`.
const fn power(n: i64) -> f64 {
    f64::from_bits(((1023 + n) as u64) << 52)
}

/// `a * a`, and what rounding it left out (Dekker's product).
#[inline]
fn square(a: f64) -> (f64, f64) {
    let c = a * (power(27) + 1.0);
    let hi = c - (c - a);
    let lo = a - hi;
    let sq = a * a;
    (sq, ((hi * hi - sq) + 2.0 * hi * lo) + lo * lo)
}

/// The length of (`x`, `y`), correctly rounded (but for lengths too small
/// to have all their digits, under 1e-307).
fn rounded(x: f64, y: f64) -> f64 {
    let (x, y) = (x.abs(), y.abs());
    // (An infinite side makes it infinite, even beside one that's no number.)
    if x == f64::INFINITY || y == f64::INFINITY {
        return f64::INFINITY;
    }
    let (a, b) = if x < y { (y, x) } else { (x, y) };
    // Too short a side to show in the answer.
    if b <= a * power(-54) {
        return a;
    }
    // Where the squares would overflow, or lose digits off the bottom.
    if a > power(500) {
        return middling(a * power(-600), b * power(-600)) * power(600);
    }
    if b < power(-450) {
        return middling(a * power(600), b * power(600)) * power(-600);
    }
    middling(a, b)
}

/// [`rounded`], for `a` at least `b` and neither so big or small that a
/// square can't be held.
#[inline]
fn middling(a: f64, b: f64) -> f64 {
    let ((aa, a_rest), (bb, b_rest)) = (square(a), square(b));
    let sum = aa + bb;
    let rest = (bb - (sum - aa)) + (a_rest + b_rest);
    // The root of the rounded sum is at most a digit out: one step of
    // Newton's, with everything the rounding left out, settles it.
    let root = sum.sqrt();
    let (rr, r_rest) = square(root);
    root + (((sum - rr) - r_rest) + rest) / (2.0 * root)
}

#[cfg(test)]
mod tests {
    use super::rounded;

    /// The whole-number test of a correctly rounded length: it's within half
    /// a step of the true one. `x` and `y` are whole and under 2^26, so the
    /// squares are too, and 2^26 or more steps of the answer's fit between.
    fn right(x: u64, y: u64) -> bool {
        let r = rounded(x as f64, y as f64);
        let n = u128::from(x * x + y * y);
        // r = m * 2^-e, with m whole: compare (2m ± 1)^2 with n * 2^(2e+2).
        let bits = r.to_bits();
        let e = 1075 - (bits >> 52) as i32;
        let m = u128::from((bits & ((1 << 52) - 1)) | (1 << 52));
        let (lo, hi) = ((2 * m - 1) * (2 * m - 1), (2 * m + 1) * (2 * m + 1));
        // (n * 2^(2e+2) may pass 128 bits: the squares are brought down instead, rounding outwards.)
        let shift = (2 * e + 2) as u32;
        let up = shift.min(n.leading_zeros());
        let down = shift - up;
        (lo >> down) <= n << up && (n << up) <= (hi >> down) + 1
    }

    #[test]
    fn lengths_are_rounded_to_the_nearest() {
        assert_eq!(rounded(3.0, -4.0), 5.0);
        let mut s = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..400_000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let (x, y) = (1 + (s & 0x3ff_ffff), (s >> 32) & 0x3ff_ffff);
            assert!(right(x, y), "{x} {y}");
        }
    }

    #[test]
    fn the_edges_are_as_they_should_be() {
        let (inf, nan) = (f64::INFINITY, f64::NAN);
        assert_eq!(rounded(0.0, -0.0).to_bits(), 0);
        assert_eq!(rounded(-2.5, 0.0), 2.5);
        assert_eq!(rounded(nan, -inf), inf);
        assert_eq!(rounded(inf, nan), inf);
        assert!(rounded(nan, 1.0).is_nan() && rounded(0.0, nan).is_nan() && rounded(nan, 0.0).is_nan());
        assert_eq!(rounded(3e300, 4e300), 5e300);
        assert_eq!(rounded(3e-200, 4e-200), 5e-200);
        assert_eq!(rounded(f64::MAX, f64::MAX), inf);
        assert_eq!(rounded(f64::from_bits(3), f64::from_bits(4)), f64::from_bits(5));
    }
}
