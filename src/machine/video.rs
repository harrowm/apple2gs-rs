//! The display: renders the Mega II/VGC video modes into a 640x400 RGB framebuffer.
//!
//! Modes: 40/80-column text, lo-res and double lo-res, hi-res and double hi-res, mixed text,
//! and Super Hi-Res (320 and 640 pixels, per-scan-line palettes, colour fill).
//!
//! The canvas is 640x400. Super Hi-Res fills it (320-mode pixels are doubled across). The Apple II
//! modes are 560x384 (280x192 doubled both ways) centred in a border of the border colour. *(Decision D10:
//! the real border is wider; this keeps the canvas a fixed size.)*
//!
//! The picture is built from memory at the moment of the call, a whole frame at a time. Scan-line
//! palette and control bytes are read per line, so a program that fills in a different palette for
//! every line looks right; changing them *during* the frame with a raster interrupt does not
//! (that needs lines rendered as the beam passes: M9).

use super::font;
use super::memory::Hw;

pub const WIDTH: usize = 640;
pub const HEIGHT: usize = 400;
const APPLE_X: usize = 40;
const APPLE_Y: usize = 8;

/// The sixteen Apple II colours as the IIGS makes them, `0xRRGGBB` (Hardware Reference table 4-3).
pub const APPLE_COLORS: [u32; 16] = [
    0x000000, 0xDD0033, 0x000099, 0xDD22DD, 0x007722, 0x555555, 0x2222FF, 0x66AAFF, 0x885500,
    0xFF6600, 0xAAAAAA, 0xFF9988, 0x11DD00, 0xFFFF00, 0x44FF99, 0xFFFFFF,
];

/// Expand a 12-bit `$0RGB` palette entry to `0xRRGGBB`.
pub fn rgb12(entry: u16) -> u32 {
    let n = |shift: u32| ((entry >> shift) & 0xF) as u32 * 17;
    n(8) << 16 | n(4) << 8 | n(0)
}

/// A rendered picture.
#[derive(Clone)]
pub struct Frame {
    /// `0x00RRGGBB`, row by row.
    pub pixels: Vec<u32>,
}

impl Frame {
    pub fn pixel(&self, x: usize, y: usize) -> u32 {
        self.pixels[y * WIDTH + x]
    }
}

/// Which graphics/text mode is showing, for one scan line of the Apple II display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    SuperHiRes,
    Text,
    LoRes,
    DoubleLoRes,
    HiRes,
    DoubleHiRes,
}

impl Hw {
    /// The video mode currently selected by the soft switches.
    pub fn video_mode(&self) -> Mode {
        let sw = &self.sw;
        if self.newvideo & 0x80 != 0 {
            Mode::SuperHiRes
        } else if sw.text {
            Mode::Text
        } else {
            match (sw.hires, sw.dhires()) {
                (false, false) => Mode::LoRes,
                (false, true) => Mode::DoubleLoRes,
                (true, false) => Mode::HiRes,
                (true, true) => Mode::DoubleHiRes,
            }
        }
    }

    /// Render the whole picture. `flash` is the state of the flashing-character phase.
    pub fn render_frame(&self, flash: bool) -> Frame {
        let border = APPLE_COLORS[(self.border & 0xF) as usize];
        let mut pixels = vec![border; WIDTH * HEIGHT];
        match self.video_mode() {
            Mode::SuperHiRes => {
                for line in 0..200 {
                    let mut row = [0u32; 640];
                    self.render_shr_line(line, &mut row);
                    for dy in 0..2 {
                        let y = line * 2 + dy;
                        pixels[y * WIDTH..(y + 1) * WIDTH].copy_from_slice(&row);
                    }
                }
            }
            mode => {
                for line in 0..192 {
                    let mut row = [0u32; 560];
                    let line_mode = if self.sw.mixed && line >= 160 && mode != Mode::Text {
                        Mode::Text
                    } else {
                        mode
                    };
                    self.render_apple_line(line_mode, line, flash, &mut row);
                    for dy in 0..2 {
                        let y = APPLE_Y + line * 2 + dy;
                        let start = y * WIDTH + APPLE_X;
                        pixels[start..start + 560].copy_from_slice(&row);
                    }
                }
            }
        }
        Frame { pixels }
    }

    /// One byte of the Mega II's main (`aux = false`) or auxiliary RAM.
    fn mega(&self, aux: bool, addr: usize) -> u8 {
        self.slow_ram[(aux as usize) << 16 | addr]
    }

    /// Display page 2 (not auxiliary memory) is selected when PAGE2 is on and 80STORE is off.
    fn page2(&self) -> bool {
        self.sw.page2 && !self.sw.store80
    }

    /// Address of text/lo-res row `row` (0-23) on the current page.
    fn text_row_addr(&self, row: usize) -> usize {
        let base = if self.page2() { 0x800 } else { 0x400 };
        base + (row % 8) * 0x80 + (row / 8) * 0x28
    }

    /// Address of hi-res line `y` (0-191) on the current page.
    fn hires_row_addr(&self, y: usize) -> usize {
        let base = if self.page2() { 0x4000 } else { 0x2000 };
        base + (y % 8) * 0x400 + ((y / 8) % 8) * 0x80 + (y / 64) * 0x28
    }

    fn render_apple_line(&self, mode: Mode, line: usize, flash: bool, row: &mut [u32; 560]) {
        match mode {
            Mode::Text => self.render_text_line(line, flash, row),
            Mode::LoRes | Mode::DoubleLoRes => self.render_lores_line(mode, line, row),
            Mode::HiRes => self.render_hires_line(line, row),
            Mode::DoubleHiRes => self.render_double_hires_line(line, row),
            Mode::SuperHiRes => unreachable!("handled by the caller"),
        }
    }

    fn render_text_line(&self, y: usize, flash: bool, row: &mut [u32; 560]) {
        let (cell_row, fy) = (y / 8, y % 8);
        let addr = self.text_row_addr(cell_row);
        let fg = APPLE_COLORS[(self.tbcolor >> 4) as usize];
        let bg = APPLE_COLORS[(self.tbcolor & 0xF) as usize];
        let cols = if self.sw.col80 { 80 } else { 40 };
        let cell_w = if self.sw.col80 { 7 } else { 14 };
        for col in 0..cols {
            let code = if self.sw.col80 {
                // 80 columns alternate auxiliary and main memory, starting with auxiliary.
                self.mega(col % 2 == 0, addr + col / 2)
            } else {
                self.mega(false, addr + col)
            };
            let (bits, inverse) = self.glyph_row(code, fy, flash);
            for px in 0..7 {
                let on = (bits >> (6 - px)) & 1 != 0;
                let colour = if on != inverse { fg } else { bg };
                let x = col * cell_w + px * (cell_w / 7);
                for dx in 0..cell_w / 7 {
                    row[x + dx] = colour;
                }
            }
        }
    }

    /// The seven pixels of glyph row `fy` for character `code` (bit 6 = leftmost), and whether
    /// the character is shown inverse.
    fn glyph_row(&self, code: u8, fy: usize, flash: bool) -> (u8, bool) {
        let alt = self.sw.altchar;
        let (ascii, inverse) = match code {
            0x00..=0x3F => (code + 0x40 - if code >= 0x20 { 0x40 } else { 0 }, true),
            0x40..=0x7F if !alt => (code - 0x40 + if code >= 0x60 { 0x20 } else { 0 }, flash),
            0x40..=0x5F => (0x7F, false), // MouseText: shown as a block
            0x60..=0x7F => (code, true),
            0x80..=0x9F => (code - 0x80 + 0x40, false),
            0xA0..=0xBF => (code - 0x80, false),
            0xC0..=0xDF => (code - 0x80, false),
            0xE0..=0xFF => (if alt { code - 0x80 } else { code - 0xA0 }, false),
        };
        let ascii = if code == 0x7F || ascii == 0x7F {
            return (0x7F, false);
        } else {
            ascii
        };
        if fy >= 7 || !(font::FIRST..=font::LAST).contains(&ascii) {
            return (0, inverse);
        }
        let g = font::GLYPHS[(ascii - font::FIRST) as usize][fy];
        // Five font columns sit in the middle of the 7-pixel cell.
        ((g << 1) & 0x7F, inverse)
    }

    fn render_lores_line(&self, mode: Mode, y: usize, row: &mut [u32; 560]) {
        let (cell_row, fy) = (y / 8, y % 8);
        let addr = self.text_row_addr(cell_row);
        let shift = if fy < 4 { 0 } else { 4 };
        if mode == Mode::LoRes {
            for col in 0..40 {
                let nib = self.mega(false, addr + col) >> shift & 0xF;
                row[col * 14..col * 14 + 14].fill(APPLE_COLORS[nib as usize]);
            }
        } else {
            for col in 0..80 {
                let b = self.mega(col % 2 == 0, addr + col / 2) >> shift & 0xF;
                // Auxiliary memory's nibbles are rotated one bit relative to main's.
                let nib = if col % 2 == 0 {
                    (b << 1 | b >> 3) & 0xF
                } else {
                    b
                };
                row[col * 7..col * 7 + 7].fill(APPLE_COLORS[nib as usize]);
            }
        }
    }

    fn render_hires_line(&self, y: usize, row: &mut [u32; 560]) {
        let addr = self.hires_row_addr(y);
        let mut on = [false; 280];
        let mut shifted = [false; 40];
        for col in 0..40 {
            let b = self.mega(false, addr + col);
            shifted[col] = b & 0x80 != 0;
            for bit in 0..7 {
                on[col * 7 + bit] = b >> bit & 1 != 0;
            }
        }
        for x in 0..280 {
            let colour = if !on[x] {
                0x000000
            } else if (x > 0 && on[x - 1]) || (x < 279 && on[x + 1]) {
                0xFFFFFF
            } else {
                // A lone pixel's colour comes from its column parity and the byte's shift bit.
                match (x % 2, shifted[x / 7]) {
                    (0, false) => APPLE_COLORS[3],
                    (1, false) => APPLE_COLORS[12],
                    (0, true) => APPLE_COLORS[6],
                    _ => APPLE_COLORS[9],
                }
            };
            row[x * 2] = colour;
            row[x * 2 + 1] = colour;
        }
    }

    fn render_double_hires_line(&self, y: usize, row: &mut [u32; 560]) {
        let addr = self.hires_row_addr(y);
        let mut bits = [false; 560];
        for col in 0..40 {
            let aux = self.mega(true, addr + col);
            let main = self.mega(false, addr + col);
            for bit in 0..7 {
                bits[col * 14 + bit] = aux >> bit & 1 != 0;
                bits[col * 14 + 7 + bit] = main >> bit & 1 != 0;
            }
        }
        for group in 0..140 {
            let g = &bits[group * 4..group * 4 + 4];
            let nib = (g[0] as usize)
                | (g[1] as usize) << 1
                | (g[2] as usize) << 2
                | (g[3] as usize) << 3;
            row[group * 4..group * 4 + 4].fill(APPLE_COLORS[nib]);
        }
    }

    /// One Super Hi-Res scan line: 640 canvas pixels from the pixel data, control byte and palette.
    pub fn render_shr_line(&self, line: usize, row: &mut [u32; 640]) {
        let ctl = self.slow_ram[0x1_9D00 + line];
        let palette = (ctl & 0xF) as usize;
        let colour = |index: usize| -> u32 {
            let at = 0x1_9E00 + palette * 32 + index * 2;
            rgb12(u16::from(self.slow_ram[at]) | u16::from(self.slow_ram[at + 1]) << 8)
        };
        let pixels = &self.slow_ram[0x1_2000 + line * 160..0x1_2000 + line * 160 + 160];
        if ctl & 0x80 != 0 {
            // 640 mode: four 2-bit pixels per byte, each from its own quarter of the palette.
            for (i, &b) in pixels.iter().enumerate() {
                for p in 0..4 {
                    let v = (b >> (6 - 2 * p) & 3) as usize;
                    let base = [8, 12, 0, 4][p];
                    row[i * 4 + p] = colour(base + v);
                }
            }
        } else {
            let fill = ctl & 0x20 != 0;
            let mut last = 0;
            for (i, &b) in pixels.iter().enumerate() {
                for p in 0..2 {
                    let mut v = (b >> (4 - 4 * p) & 0xF) as usize;
                    if fill {
                        // Colour 0 repeats the last non-zero colour on the line.
                        if v == 0 {
                            v = last;
                        } else {
                            last = v;
                        }
                    }
                    let c = colour(v);
                    row[(i * 2 + p) * 2] = c;
                    row[(i * 2 + p) * 2 + 1] = c;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw() -> Hw {
        Hw::new(vec![0; 0x40000], 1024).unwrap()
    }

    /// A machine in text mode whose text pages are all spaces (zeroed memory is inverse `@`).
    fn text_hw() -> Hw {
        let mut h = hw();
        h.slow_ram[0x400..0xC00].fill(0xA0);
        h.slow_ram[0x1_0400..0x1_0C00].fill(0xA0);
        h.sw.text = true;
        h
    }

    /// The canvas position of an Apple II pixel (x 0-559, y 0-383).
    fn at(f: &Frame, x: usize, y: usize) -> u32 {
        f.pixel(APPLE_X + x, APPLE_Y + y)
    }

    #[test]
    fn rgb12_expands_nibbles() {
        assert_eq!(rgb12(0x0000), 0x000000);
        assert_eq!(rgb12(0x0FFF), 0xFFFFFF);
        assert_eq!(rgb12(0x0F80), 0xFF8800);
    }

    #[test]
    fn border_and_text_colours() {
        let mut h = text_hw();
        h.border = 0x06;
        h.tbcolor = 0xF0; // white on black
        let f = h.render_frame(false);
        assert_eq!(f.pixel(0, 0), APPLE_COLORS[6], "border");
        assert_eq!(at(&f, 0, 0), 0x000000, "blank text cell is the background");
    }

    #[test]
    fn a_letter_has_pixels_and_inverse_swaps_them() {
        let mut h = text_hw();
        h.tbcolor = 0xF0;
        h.slow_ram[0x400] = 0xC1; // 'A', normal
        let normal = h.render_frame(false);
        h.slow_ram[0x400] = 0x01; // 'A', inverse
        let inverse = h.render_frame(false);
        let lit = |f: &Frame| {
            (0..16)
                .flat_map(|y| (0..14).map(move |x| (x, y)))
                .filter(|&(x, y)| at(f, x, y) == 0xFFFFFF)
                .count()
        };
        assert!(lit(&normal) > 10 && lit(&normal) < 100);
        assert_eq!(lit(&normal) + lit(&inverse), 14 * 16);
    }

    #[test]
    fn eighty_columns_use_aux_for_even_columns() {
        let mut h = text_hw();
        h.tbcolor = 0xF0;
        h.sw.col80 = true;
        h.slow_ram[0x400] = 0xA0; // main, column 1: blank
        h.slow_ram[0x1_0400] = 0xC1; // aux, column 0: 'A'
        let f = h.render_frame(false);
        let lit = |x0: usize| {
            (0..16)
                .flat_map(|y| (0..7).map(move |x| (x0 + x, y)))
                .filter(|&(x, y)| at(&f, x, y) == 0xFFFFFF)
                .count()
        };
        assert!(lit(0) > 5, "aux character drawn in column 0");
        assert_eq!(lit(7), 0);
    }

    #[test]
    fn lores_blocks_use_low_nibble_on_top() {
        let mut h = hw();
        h.sw.text = false;
        h.slow_ram[0x400] = 0xF1; // top deep red-ish colour 1, bottom white
        let f = h.render_frame(false);
        assert_eq!(at(&f, 3, 2), APPLE_COLORS[1]);
        assert_eq!(at(&f, 3, 12), APPLE_COLORS[15]);
        assert_eq!(h.video_mode(), Mode::LoRes);
    }

    #[test]
    fn mixed_mode_shows_text_at_the_bottom() {
        let mut h = text_hw();
        h.sw.text = false;
        h.sw.mixed = true;
        h.tbcolor = 0xF2;
        let f = h.render_frame(false);
        assert_eq!(
            at(&f, 0, 2 * 170),
            APPLE_COLORS[2],
            "text background below line 160"
        );
        assert_eq!(at(&f, 0, 2 * 10), APPLE_COLORS[0], "lores black above");
    }

    #[test]
    fn hires_pixels_are_white_when_adjacent_and_coloured_when_alone() {
        let mut h = hw();
        h.sw.text = false;
        h.sw.hires = true;
        h.slow_ram[0x2000] = 0b0000_0111; // pixels 0-2 on
        h.slow_ram[0x2001] = 0b0000_0001; // pixel 7 alone (odd column parity 1)
        let f = h.render_frame(false);
        assert_eq!(at(&f, 2, 0), 0xFFFFFF);
        assert_eq!(
            at(&f, 14, 0),
            APPLE_COLORS[12],
            "lone pixel at odd column: green"
        );
        assert_eq!(at(&f, 6, 0), 0x000000, "pixel 3 is off");
    }

    /// Super Hi-Res test machine: SHR on, palette 0 colour n = grey of level n.
    fn shr() -> Hw {
        let mut h = hw();
        h.newvideo = 0x80;
        for n in 0..16 {
            let g = n as u16;
            let v = g << 8 | g << 4 | g;
            h.slow_ram[0x1_9E00 + n * 2] = v as u8;
            h.slow_ram[0x1_9E00 + n * 2 + 1] = (v >> 8) as u8;
        }
        h
    }

    #[test]
    fn shr_320_mode_doubles_pixels_and_high_nibble_is_first() {
        let mut h = shr();
        h.slow_ram[0x1_2000] = 0xF3; // pixels: colour 15 then colour 3
        let f = h.render_frame(false);
        assert_eq!(f.pixel(0, 0), 0xFFFFFF);
        assert_eq!(f.pixel(1, 1), 0xFFFFFF);
        assert_eq!(f.pixel(2, 0), 0x333333);
        assert_eq!(f.pixel(3, 0), 0x333333);
    }

    #[test]
    fn shr_uses_the_palette_named_by_the_control_byte() {
        let mut h = shr();
        h.slow_ram[0x1_2000 + 160] = 0x10; // line 1: colour 1
        h.slow_ram[0x1_9D01] = 0x02; // line 1 uses palette 2
        h.slow_ram[0x1_9E00 + 2 * 32 + 2] = 0x00; // palette 2, colour 1 = $0F00 = red
        h.slow_ram[0x1_9E00 + 2 * 32 + 3] = 0x0F;
        let f = h.render_frame(false);
        assert_eq!(f.pixel(0, 2), 0xFF0000);
        assert_eq!(f.pixel(0, 0), 0x000000);
    }

    #[test]
    fn shr_fill_mode_repeats_the_last_colour_over_zeros() {
        let mut h = shr();
        h.slow_ram[0x1_9D00] = 0x20;
        h.slow_ram[0x1_2000] = 0x50; // colour 5 then colour 0
        h.slow_ram[0x1_2001] = 0x00; // 0, 0
        let f = h.render_frame(false);
        assert_eq!(f.pixel(2, 0), 0x555555, "zero takes the colour to its left");
        assert_eq!(f.pixel(4, 0), 0x555555);
        // Without fill mode the zero is the palette's colour 0.
        h.slow_ram[0x1_9D00] = 0x00;
        assert_eq!(h.render_frame(false).pixel(2, 0), 0x000000);
    }

    #[test]
    fn shr_640_mode_picks_colours_from_four_palette_groups() {
        let mut h = shr();
        h.slow_ram[0x1_9D00] = 0x80;
        h.slow_ram[0x1_2000] = 0b01_10_11_00; // pixel values 1, 2, 3, 0
        let f = h.render_frame(false);
        assert_eq!(f.pixel(0, 0), 0x999999, "pixel 0: palette entry 8 + 1");
        assert_eq!(f.pixel(1, 0), 0xEEEEEE, "pixel 1: entry 12 + 2");
        assert_eq!(f.pixel(2, 0), 0x333333, "pixel 2: entry 0 + 3");
        assert_eq!(f.pixel(3, 0), 0x444444, "pixel 3: entry 4 + 0");
    }
}
