//! Light in 32 bits.

const MANTISSA: i32 = 9;
const BIAS: i32 = 15;
/// (2^9 - 1) / 2^9 * 2^(31 - 15)
const BRIGHTEST: f32 = 65408.0;

/// Three numbers with 9 bits each and a common exponent of 5 bits: the graphics
/// device's `Rgb9e5Ufloat`.
pub(crate) fn pack(rgb: [f32; 3]) -> u32 {
    // Written like this, what is not a number becomes 0.
    let rgb = rgb.map(|c| if c > 0.0 { c.min(BRIGHTEST) } else { 0.0 });
    let largest = rgb[0].max(rgb[1]).max(rgb[2]);
    let power = |e: i32| (e as f32).exp2();
    // The exponent of the number itself, without the inexactness of `log2`.
    let floor_log2 = ((largest.to_bits() >> 23) as i32) - 127;
    let mut exponent = floor_log2.max(-BIAS - 1) + 1 + BIAS;
    if (largest / power(exponent - BIAS - MANTISSA)).round() >= power(MANTISSA) {
        exponent += 1;
    }
    let step = power(exponent - BIAS - MANTISSA);
    let [r, g, b] = rgb.map(|c| (c / step).round() as u32);
    r | g << 9 | b << 18 | (exponent as u32) << 27
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(packed: u32) -> [f32; 3] {
        let step = (((packed >> 27) as i32 - BIAS - MANTISSA) as f32).exp2();
        [0, 9, 18].map(|shift| ((packed >> shift) & 511) as f32 * step)
    }

    #[test]
    fn packing_keeps_colours() {
        for rgb in [
            [0.0; 3],
            [1.0, 0.5, 0.25],
            [0.999_9, 0.0, 0.3],
            [12.3, 700.0, 0.0],
            [1e-4, 2e-5, 0.0],
            [BRIGHTEST; 3],
        ] {
            let largest = rgb.into_iter().fold(0.0, f32::max);
            for (a, b) in unpack(pack(rgb)).into_iter().zip(rgb) {
                assert!((a - b).abs() <= largest / 500.0 + 1e-7, "{rgb:?}: {a}");
            }
        }
        // As the specification of the format has it.
        assert_eq!(pack([1.0, 0.0, 0.0]), 16 << 27 | 256);
        assert_eq!(unpack(pack([f32::NAN, -1.0, 2.0])), [0.0, 0.0, 2.0]);
        assert_eq!(unpack(pack([f32::INFINITY; 3])), [BRIGHTEST; 3]);
    }
}
