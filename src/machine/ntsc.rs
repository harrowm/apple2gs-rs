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

    fn channels(rgb: u32) -> [i32; 3] {
        [
            (rgb >> 16 & 255) as i32,
            (rgb >> 8 & 255) as i32,
            (rgb & 255) as i32,
        ]
    }

    fn assert_close(got: u32, want: [i32; 3]) {
        let got = channels(got);
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1),
            "{got:?} is not within one of {want:?}"
        );
    }

    #[test]
    fn the_yiq_matrix_gives_the_standard_rgb() {
        // Worked by hand from the NTSC matrix, including negative I and Q.
        assert_close(yiq_to_rgb(0.5, 0.1, 0.1), [168, 104, 143]);
        assert_close(yiq_to_rgb(0.5, -0.1, 0.2), [135, 101, 243]);
        assert_close(yiq_to_rgb(0.3, 0.2, -0.15), [102, 87, 0]);
        assert_close(yiq_to_rgb(0.8, -0.2, -0.1), [139, 234, 217]);
        assert_eq!(yiq_to_rgb(1.0, 0.0, 0.0), 0xFFFFFF);
        assert_eq!(yiq_to_rgb(0.0, 0.0, 0.0), 0);
        // Red sits in the top byte, blue in the bottom.
        assert!(yiq_to_rgb(0.5, 0.4, 0.0) >> 16 > 200);
    }

    #[test]
    fn the_decoder_gives_the_colours_worked_out_from_the_subcarrier_sums() {
        let pair = dots_from(|n| n % 4 < 2);
        assert_close(decode_line_with(&pair, 0.4, 0.9)[100], [251, 17, 255]);
        assert_close(decode_line_with(&pair, 0.0, 1.0)[100], [255, 10, 204]);
        let single = dots_from(|n| n % 4 == 1);
        assert_close(decode_line_with(&single, 1.0, 0.5)[100], [3, 81, 134]);
        assert_close(decode_line_with(&single, 1.0, 0.5)[103], [3, 81, 134]);
        // No saturation: the same brightness, no colour.
        let grey = channels(decode_line_with(&pair, 0.4, 0.0)[100]);
        assert!(grey.iter().all(|&c| (c - 128).abs() <= 1), "{grey:?}");
    }
}
