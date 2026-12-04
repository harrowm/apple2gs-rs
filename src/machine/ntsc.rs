//! A software NTSC decoder: turns a line of display dots into the colours a composite monitor shows.
//!
//! The Apple II makes colour by timing alone. Its video shifter outputs one bit per dot at 14.318 MHz,
//! exactly four dots per cycle of the 3.579545 MHz colour subcarrier, so a pattern of dots that repeats
//! every four dots is a steady chroma signal: its position in the cycle is the hue and the fraction of
//! lit dots is the brightness. A monitor separates this "composite" signal into brightness (Y) and two
//! colour axes (I and Q) by averaging over one subcarrier cycle and multiplying by the subcarrier.
//! `decode_line` does the same sums on the 560 dots of a line. Solid colours, and the fringes where
//! lit dots meet dark ones, then come out as they do on a real colour monitor rather than from a table.
//!
//! The hi-res high bit (a half-dot delay) is handled by the caller as a one-dot shift of that byte's
//! dots. *(verify: the phase, saturation and filter shape are matched by eye to recordings of an
//! Apple II on a composite monitor, not derived from a circuit.)*

/// Dots in a line.
pub const DOTS: usize = 560;

/// Subcarrier phase of dot 0, in quarter cycles, chosen so that violet is an even hi-res pixel.
const PHASE: f32 = 0.4;
/// Colour gain: how saturated the decoded chroma is.
const SATURATION: f32 = 0.9;

/// Decode 560 dots (lit = true) to `0xRRGGBB`.
pub fn decode_line(dots: &[bool; DOTS]) -> [u32; DOTS] {
    decode_line_with(dots, PHASE, SATURATION)
}

/// `decode_line` with the phase (in quarter cycles) and saturation given.
pub fn decode_line_with(dots: &[bool; DOTS], phase0: f32, saturation: f32) -> [u32; DOTS] {
    let mut out = [0u32; DOTS];
    let sample = |n: isize| -> f32 {
        if (0..DOTS as isize).contains(&n) {
            f32::from(u8::from(dots[n as usize]))
        } else {
            0.0
        }
    };
    for (n, px) in out.iter_mut().enumerate() {
        let (mut y, mut i, mut q) = (0.0, 0.0, 0.0);
        // One subcarrier cycle (four dots) centred on this dot.
        for k in -1..=2isize {
            let s = sample(n as isize + k);
            let phase = std::f32::consts::FRAC_PI_2 * ((n as isize + k) as f32 + phase0);
            y += s;
            i += s * phase.cos();
            q += s * phase.sin();
        }
        y /= 4.0;
        i *= 0.5 * saturation;
        q *= 0.5 * saturation;
        *px = yiq_to_rgb(y, i, q);
    }
    out
}

/// The standard NTSC YIQ to RGB matrix.
pub fn yiq_to_rgb(y: f32, i: f32, q: f32) -> u32 {
    let r = y + 0.956 * i + 0.621 * q;
    let g = y - 0.272 * i - 0.647 * q;
    let b = y - 1.106 * i + 1.703 * q;
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    c(r) << 16 | c(g) << 8 | c(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dots_from(pattern: impl Fn(usize) -> bool) -> [bool; DOTS] {
        std::array::from_fn(pattern)
    }

    #[test]
    fn solid_white_and_black_have_no_colour() {
        let white = decode_line(&dots_from(|_| true));
        let black = decode_line(&dots_from(|_| false));
        assert_eq!(white[100], 0xFFFFFF);
        assert_eq!(black[100], 0x000000);
    }

    #[test]
    fn a_pattern_repeating_every_four_dots_is_a_steady_colour() {
        // Two on, two off: a saturated colour at half brightness.
        let line = decode_line(&dots_from(|n| n % 4 < 2));
        assert_eq!(line[100], line[101]);
        assert_eq!(line[100], line[200]);
        let (r, g, b) = (
            (line[100] >> 16) & 255,
            (line[100] >> 8) & 255,
            line[100] & 255,
        );
        assert!(
            r.max(g).max(b) - r.min(g).min(b) > 60,
            "{r} {g} {b} should be coloured"
        );
    }

    #[test]
    fn every_other_dot_is_grey() {
        // A pattern with period two has no energy at the subcarrier, so it is plain grey.
        let line = decode_line(&dots_from(|n| n % 2 == 0));
        let (r, g, b) = (
            (line[100] >> 16) & 255,
            (line[100] >> 8) & 255,
            line[100] & 255,
        );
        assert!(r.abs_diff(g) < 4 && g.abs_diff(b) < 4, "{r} {g} {b}");
    }
}
