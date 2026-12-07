//! The display: renders the Mega II/VGC video modes and the border into a 720x480 RGB framebuffer.
//!
//! Modes: 40/80-column text, lo-res and double lo-res, hi-res and double hi-res, mixed text,
//! and Super Hi-Res (320 and 640 pixels, per-scan-line palettes, colour fill).
//!
//! The picture is 640x400 (200 lines, each drawn twice) with a 40-pixel border all round, 720x480 in all.
//! Super Hi-Res fills the picture (320-mode pixels are doubled across). The Apple II modes are 560x384
//! (280x192 doubled both ways) centred in it, and the rest is border.
//!
//! The picture is drawn **as the beam passes**: after every instruction (and before every write into
//! the SHR area) the pixels the beam has crossed since last time are drawn from the memory and switches
//! as they are now, in whichever mode is on. A raster interrupt that changes the palette or control byte
//! part-way down the screen, a program that rewrites a palette entry in the middle of a line, or one that
//! switches mode part-way down the frame, therefore shows up where the real machine shows it. The finished
//! frame is kept for `render_frame`.
//!
//! The border colour is a timeline: every write to `$C034` is logged with its time (`Hw::border_log`), and
//! the border pixels of a frame are looked up in it by the time the beam passes them. A program that changes
//! the border part-way along a line (the X-Mas demo paints its scroller that way) gets stripes, as on a real
//! monitor. A frame is shown once its bottom border has been drawn.

use super::clock::{LINES_PER_FRAME, TICKS_PER_FRAME, TICKS_PER_LINE};
use super::font;
use super::interrupts::DISPLAY_START;
use super::memory::Hw;

/// The picture (200 lines, doubled) and the border round it, in pixels of the finished frame.
pub const PICTURE_WIDTH: usize = 640;
pub const PICTURE_HEIGHT: usize = 400;
pub const BORDER_X: usize = 40;
pub const BORDER_Y: usize = 40;
pub const WIDTH: usize = PICTURE_WIDTH + 2 * BORDER_X;
pub const HEIGHT: usize = PICTURE_HEIGHT + 2 * BORDER_Y;
/// Scan lines of border above and below the 200 display lines (each is two pixel rows).
const BORDER_LINES: u64 = (BORDER_Y / 2) as u64;
/// Scan lines in the finished frame: the display and its border above and below.
const VISIBLE_LINES: usize = HEIGHT / 2;
/// The first scan line after the bottom border: the frame is complete when the beam gets here.
pub(crate) const FRAME_END: u64 = DISPLAY_START + 200 + BORDER_LINES;
/// A canvas pixel the border shows through (the canvas is 640x200 and has no border of its own).
const BORDER: u32 = 0xFF00_0000;
/// Apple II pictures sit this far into the 640 pixels of the picture, and this many rows down.
const APPLE_X: usize = 40;
/// Dots by which double hi-res lags hi-res on a composite monitor. *(verify)*
const DHR_DELAY: usize = 1;
#[cfg(test)]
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
    /// The pixel at (`x`, `y`) of the 640x400 picture, inside the border.
    pub fn pixel(&self, x: usize, y: usize) -> u32 {
        self.pixels[(y + BORDER_Y) * WIDTH + x + BORDER_X]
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

/// Tick within a line at which the 640 SHR pixels start (slow cycle 25 of 65), and how many ticks they take.
const ACTIVE_START: u64 = 352;
const ACTIVE_TICKS: u64 = 560;

/// The Super Hi-Res picture being drawn by the beam, and the last complete frame.
pub struct ShrRaster {
    /// Absolute scan line (counted from power-on) the beam is on, and how many of its 640 pixels are drawn.
    line: u64,
    x: usize,
    /// Fill mode: the last non-zero colour on this line so far.
    fill_last: usize,
    building: Vec<u32>,
    shown: Vec<u32>,
    shown_valid: bool,
    /// The frame number (counted from power-on) of `shown`, to find its border in the log.
    shown_frame: u64,
    /// The next absolute scan line to draw when the display is not Super Hi-Res.
    apple_next: u64,
}

impl ShrRaster {
    fn new(line: u64) -> Self {
        ShrRaster {
            line,
            x: 0,
            fill_last: 0,
            building: vec![0; PICTURE_WIDTH * 200],
            shown: vec![0; PICTURE_WIDTH * 200],
            shown_valid: false,
            shown_frame: 0,
            apple_next: line,
        }
    }
}

impl ShrRaster {
    /// The beam has finished the bottom border of the frame it is on: that frame is now the one shown.
    fn finish_frame(&mut self) {
        self.finish_frame_at(self.line);
    }

    fn finish_frame_at(&mut self, line: u64) {
        std::mem::swap(&mut self.building, &mut self.shown);
        self.building.copy_from_slice(&self.shown);
        self.shown_valid = true;
        self.shown_frame = line / LINES_PER_FRAME;
    }
}

impl Hw {
    /// Use the character generator in `bytes` (the `roms/charrom.bin` layout, see `font::CharRom`)
    /// instead of the built-in font. Returns false, changing nothing, if the size is wrong.
    pub fn set_chargen(&mut self, bytes: &[u8]) -> bool {
        match super::font::CharRom::from_bytes(bytes) {
            Some(rom) => {
                self.chargen = Some(Box::new(rom));
                true
            }
            None => false,
        }
    }

    /// Draw the Super Hi-Res pixels the beam has passed up to `now`.
    pub fn raster_to(&mut self, now: u64) {
        let target = now / TICKS_PER_LINE;
        let shr = self.newvideo & 0x80 != 0;
        let mut r = match self.raster.take() {
            Some(r) => r,
            None => Box::new(ShrRaster::new(target)),
        };
        if !shr {
            self.raster_apple(&mut r, now, target);
            self.raster = Some(r);
            return;
        }
        // If the screen was off a long time, skip whole frames of lines.
        if target > r.line + 2 * LINES_PER_FRAME {
            r.line = target - LINES_PER_FRAME;
            r.x = 0;
        }
        while r.line <= target {
            let frame_line = r.line % LINES_PER_FRAME;
            let row = frame_line.wrapping_sub(DISPLAY_START);
            let end_x = if r.line < target {
                PICTURE_WIDTH
            } else {
                let tick = now % TICKS_PER_LINE;
                (tick.saturating_sub(ACTIVE_START) * PICTURE_WIDTH as u64 / ACTIVE_TICKS)
                    .min(PICTURE_WIDTH as u64) as usize
            };
            if row < 200 && end_x > r.x {
                let row = row as usize;
                let (x0, mut last) = (r.x, r.fill_last);
                self.shr_span(
                    row,
                    x0,
                    end_x,
                    &mut last,
                    &mut r.building[row * PICTURE_WIDTH..(row + 1) * PICTURE_WIDTH],
                );
                r.fill_last = last;
                r.x = end_x;
            }
            if r.line == target {
                break;
            }
            // The line is finished.
            if frame_line == FRAME_END - 1 {
                r.finish_frame();
            }
            r.line += 1;
            r.x = 0;
            r.fill_last = 0;
        }
        // If Super Hi-Res goes off now, the Apple II picture starts from the line the beam is on.
        r.apple_next = r.line;
        self.raster = Some(r);
    }

    /// Draw the Apple II display lines the beam has reached by `now`, each from the switches and
    /// memory as they are when the line begins.
    fn raster_apple(&self, r: &mut ShrRaster, now: u64, target: u64) {
        r.x = 0;
        // If the screen was off a long time, skip whole frames of lines.
        if target > r.apple_next + 2 * LINES_PER_FRAME {
            r.apple_next = target - LINES_PER_FRAME;
        }
        // A line is drawn once the beam reaches the start of its picture.
        let ready = if now % TICKS_PER_LINE >= ACTIVE_START {
            Some(target)
        } else {
            target.checked_sub(1)
        };
        let flash = (now / (super::clock::MASTER_HZ as u64 / 2)).is_multiple_of(2);
        let mode = self.video_mode();
        while ready.is_some_and(|last| r.apple_next <= last) {
            let frame_line = r.apple_next % LINES_PER_FRAME;
            let row = frame_line.wrapping_sub(DISPLAY_START);
            if frame_line == FRAME_END {
                r.finish_frame_at(r.apple_next);
            }
            if row < 200 {
                let row = row as usize;
                // The Apple II picture is 192 lines, centred in the 200-line display, with the border
                // showing through round it. Every row goes into the same canvas as Super Hi-Res, so a
                // program can switch between them part-way down the frame.
                let out = &mut r.building[row * PICTURE_WIDTH..(row + 1) * PICTURE_WIDTH];
                out.fill(BORDER);
                if (4..196).contains(&row) {
                    let line = row - 4;
                    let line_mode = if self.sw.mixed && line >= 160 && mode != Mode::Text {
                        Mode::Text
                    } else {
                        mode
                    };
                    let mut px = [0u32; 560];
                    self.render_apple_line(line_mode, line, flash, &mut px);
                    out[APPLE_X..APPLE_X + 560].copy_from_slice(&px);
                }
            }
            r.apple_next += 1;
        }
        r.line = target;
    }

    /// Canvas pixels `x0..x1` of Super Hi-Res line `line`, from memory as it is now. `last` carries
    /// fill mode's "last colour" along the line.
    fn shr_span(&self, line: usize, x0: usize, x1: usize, last: &mut usize, out: &mut [u32]) {
        let ctl = self.slow_ram[0x1_9D00 + line];
        let palette = (ctl & 0xF) as usize;
        let colour = |index: usize| -> u32 {
            let at = 0x1_9E00 + palette * 32 + index * 2;
            rgb12(u16::from(self.slow_ram[at]) | u16::from(self.slow_ram[at + 1]) << 8)
        };
        let pixels = &self.slow_ram[0x1_2000 + line * 160..0x1_2000 + line * 160 + 160];
        if ctl & 0x80 != 0 {
            for (x, px) in out.iter_mut().enumerate().take(x1).skip(x0) {
                let p = x % 4;
                let v = (pixels[x / 4] >> (6 - 2 * p) & 3) as usize;
                *px = colour([8, 12, 0, 4][p] + v);
            }
        } else {
            let fill = ctl & 0x20 != 0;
            // Fill mode needs the colours of the pixels before x0 too (only their last non-zero one,
            // which `last` already holds when the span continues a line).
            for (x, px) in out.iter_mut().enumerate().take(x1).skip(x0) {
                let n = x / 2;
                let mut v = (pixels[n / 2] >> (4 - 4 * (n % 2)) & 0xF) as usize;
                if fill {
                    if v == 0 {
                        v = *last;
                    } else {
                        *last = v;
                    }
                }
                *px = colour(v);
            }
        }
    }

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
        // The 640x200 picture, with BORDER where the border shows through.
        let mut canvas = vec![BORDER; PICTURE_WIDTH * 200];
        let mut frame = None;
        match self.video_mode() {
            // The last complete frame the beam drew, whatever mix of modes it was in.
            _ if self.raster.as_ref().is_some_and(|r| r.shown_valid) => {
                let r = self.raster.as_ref().unwrap();
                canvas.copy_from_slice(&r.shown);
                frame = Some(r.shown_frame);
            }
            Mode::SuperHiRes => {
                for line in 0..200 {
                    let mut row = [0u32; 640];
                    self.render_shr_line(line, &mut row);
                    canvas[line * PICTURE_WIDTH..(line + 1) * PICTURE_WIDTH].copy_from_slice(&row);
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
                    let start = (line + 4) * PICTURE_WIDTH + APPLE_X;
                    canvas[start..start + 560].copy_from_slice(&row);
                }
            }
        }
        let border = self.border_pixels(frame);
        let mut pixels = vec![0u32; WIDTH * HEIGHT];
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let in_picture = (BORDER_X..BORDER_X + PICTURE_WIDTH).contains(&x)
                    && (BORDER_Y..BORDER_Y + PICTURE_HEIGHT).contains(&y);
                let mut p = if in_picture {
                    canvas[(y - BORDER_Y) / 2 * PICTURE_WIDTH + x - BORDER_X]
                } else {
                    BORDER
                };
                if p == BORDER {
                    p = border[y / 2 * WIDTH + x];
                }
                pixels[y * WIDTH + x] = p;
            }
        }
        Frame { pixels }
    }

    /// Note a write of colour `colour` to the border register at the current time.
    pub(crate) fn log_border(&mut self, colour: u8) {
        if self.border_log.last().map(|e| e.1) == Some(colour) {
            return;
        }
        self.border_log.push((self.time, colour));
        if self.border_log.len() > 8192 {
            // Keep a few frames, and the colour in force at the start of them.
            let cutoff = self.time.saturating_sub(4 * TICKS_PER_FRAME);
            let keep_from = self
                .border_log
                .partition_point(|e| e.0 < cutoff)
                .saturating_sub(1);
            self.border_log.drain(..keep_from);
        }
    }

    /// The border colour at every pixel of every scan line of frame `frame` (`VISIBLE_LINES` lines of
    /// `WIDTH` pixels, from `BORDER_LINES` above the display), by when the beam passes it. With no frame
    /// (nothing has been drawn by the beam yet) the border is the colour it is now.
    fn border_pixels(&self, frame: Option<u64>) -> Vec<u32> {
        let now = APPLE_COLORS[(self.border & 0xF) as usize];
        let mut out = vec![now; WIDTH * VISIBLE_LINES];
        let (Some(frame), false) = (frame, self.border_log.is_empty()) else {
            return out;
        };
        let log = &self.border_log;
        let first_line = (frame * LINES_PER_FRAME + DISPLAY_START) as i64 - BORDER_LINES as i64;
        let mut next = 0;
        for line in 0..VISIBLE_LINES {
            // The tick at which this line's picture starts (pixel `BORDER_X`).
            let base = (first_line + line as i64) * TICKS_PER_LINE as i64 + ACTIVE_START as i64;
            for x in 0..WIDTH {
                // One pixel is 7/8 of a tick.
                let tick = base + (x as i64 - BORDER_X as i64) * 7 / 8;
                while next < log.len() && log[next].0 as i64 <= tick {
                    next += 1;
                }
                let colour = log[next.saturating_sub(1)].1;
                out[line * WIDTH + x] = APPLE_COLORS[usize::from(colour & 0xF)];
            }
        }
        out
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
        if let Some(rom) = &self.chargen {
            // MouseText: codes $40-$5F with the alternate set on, drawn from their own 32 glyphs.
            if alt && (0x40..=0x5F).contains(&code) {
                return (rom.mouse_row(code - 0x40, fy), false);
            }
            // $7F is a solid block (cursor), as in the built-in font.
            if code == 0x7F || ascii == 0x7F {
                return (0x7F, false);
            }
            return (rom.ascii_row(ascii, fy), inverse);
        }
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
        // With AN3 cleared but 80COL off (neither of double high-res's two conditions fully met) the
        // video hardware ignores the half-dot delay that the high bit asks for: orange and blue
        // become the violet and green of the other byte half. Prince of Persia switches AN3 to
        // make the screen change colour. *(verify on a real IIGS: this is the //e behaviour)*
        let ignore_shift = !self.sw.an[3] && !self.sw.col80;
        let mut dots = [false; 560];
        for col in 0..40 {
            let b = self.mega(false, addr + col);
            shifted[col] = b & 0x80 != 0 && !ignore_shift;
            // On a composite monitor each pixel is two dots, and a byte with its high bit set is
            // delayed by one dot (the previous dot's level is held for that one dot).
            let base = col * 14;
            if shifted[col] && base > 0 {
                dots[base] = dots[base - 1];
            }
            for bit in 0..7 {
                let lit = b >> bit & 1 != 0;
                for half in 0..2 {
                    let at = base + bit * 2 + half + usize::from(shifted[col]);
                    if at < 560 {
                        dots[at] = lit;
                    }
                }
            }
            for bit in 0..7 {
                on[col * 7 + bit] = b >> bit & 1 != 0;
            }
        }
        if self.ntsc {
            *row = super::ntsc::decode_line(&dots);
            return;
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
        if self.ntsc {
            // Double hi-res dots reach the composite signal one dot later than hi-res dots do.
            let mut late = [false; 560];
            late[DHR_DELAY..].copy_from_slice(&bits[..560 - DHR_DELAY]);
            *row = super::ntsc::decode_line(&late);
            return;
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

    /// Screen position of Apple II line `line` (0-191), pixel `x` (0-559).
    fn apple_px(f: &Frame, x: usize, line: usize) -> u32 {
        f.pixel(APPLE_X + x, APPLE_Y + line * 2)
    }

    /// Hue class of an `0xRRGGBB` colour: which of red, green, blue is strongest.
    fn strongest(c: u32) -> char {
        let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
        if g > r && g > b {
            'g'
        } else if b > g && r > g {
            'v' // violet: red and blue over green
        } else if b > r {
            'b'
        } else {
            'o' // orange: red over blue
        }
    }

    #[test]
    fn composite_colour_gives_the_four_hires_hues_and_white_for_adjacent_pixels() {
        let mut h = hw();
        h.sw.text = false;
        h.sw.hires = true;
        h.ntsc = true;
        // Lone pixels: x = 0 (even) and 7 (odd) unshifted, 14 (even) and 21 (odd) shifted.
        h.slow_ram[0x2000] = 0b0000_0001;
        h.slow_ram[0x2001] = 0b0000_0001;
        h.slow_ram[0x2002] = 0b1000_0001;
        h.slow_ram[0x2003] = 0b1000_0001;
        h.slow_ram[0x2004] = 0b0111_1111; // seven adjacent pixels
        let f = h.render_frame(false);
        assert_eq!(
            strongest(apple_px(&f, 1, 0)),
            'v',
            "even, unshifted: violet"
        );
        assert_eq!(strongest(apple_px(&f, 15, 0)), 'g', "odd, unshifted: green");
        assert_eq!(strongest(apple_px(&f, 30, 0)), 'b', "even, shifted: blue");
        assert_eq!(strongest(apple_px(&f, 44, 0)), 'o', "odd, shifted: orange");
        let mid = apple_px(&f, 63, 0);
        let (r, g, b) = ((mid >> 16) & 255, (mid >> 8) & 255, mid & 255);
        assert!(
            r > 200 && g > 200 && b > 200,
            "a run of lit pixels is white: {mid:06X}"
        );
    }

    #[test]
    fn an3_cleared_with_80col_off_drops_the_high_bit_shift() {
        let mut h = hw();
        h.sw.text = false;
        h.sw.hires = true;
        h.slow_ram[0x2000] = 0x81; // pixel 0 alone, with the shift bit
        h.sw.an[3] = true;
        assert_eq!(
            apple_px(&h.render_frame(false), 0, 0),
            APPLE_COLORS[6],
            "blue"
        );
        h.sw.an[3] = false;
        assert_eq!(
            apple_px(&h.render_frame(false), 0, 0),
            APPLE_COLORS[3],
            "violet"
        );
        h.sw.col80 = true; // now it is double high-res instead
        assert_ne!(apple_px(&h.render_frame(false), 0, 0), APPLE_COLORS[6]);
    }

    #[test]
    fn apple_ii_lines_are_drawn_in_the_mode_in_force_as_the_beam_reaches_them() {
        let mut h = hw();
        h.slow_ram[0x400..0x800].fill(0xA0); // blank text page
        h.slow_ram[0x2880] = 0x7F; // hires line 10
        h.slow_ram[0x3228] = 0x7F; // hires line 100
        let base = 3 * LINES_PER_FRAME;
        let at_line = |abs: u64| abs * TICKS_PER_LINE + ACTIVE_START + 1;
        h.raster_to(at_line(base));
        for abs in base..=base + FRAME_END + 1 {
            if abs == base + DISPLAY_START + 4 + 96 {
                h.sw.text = false;
                h.sw.hires = true; // switch to hires half way down the picture
            }
            h.raster_to(at_line(abs));
        }
        let f = h.render_frame(false);
        assert_eq!(
            apple_px(&f, 0, 10),
            0x000000,
            "line 10 was text, not the hires bits"
        );
        assert_eq!(apple_px(&f, 3, 100), 0xFFFFFF, "line 100 was hires");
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

    /// Colour 1 of palette 0 is set to `entry`.
    fn set_colour1(h: &mut Hw, entry: u16) {
        h.slow_ram[0x1_9E02] = entry as u8;
        h.slow_ram[0x1_9E03] = (entry >> 8) as u8;
    }

    /// Run the beam to the start of frame line `line` (plus `tick` ticks) of frame 0.
    fn beam_to(h: &mut Hw, line: u64, tick: u64) {
        h.time = line * TICKS_PER_LINE + tick;
        h.raster_to(h.time);
    }

    #[test]
    fn a_brief_switch_off_in_the_blanking_interval_does_not_blank_the_picture() {
        let mut h = shr();
        h.slow_ram[0x1_2000..0x1_2000 + 160 * 200].fill(0x11);
        set_colour1(&mut h, 0x0F00);
        beam_to(&mut h, DISPLAY_START, 0);
        beam_to(&mut h, FRAME_END + 1, 0);
        assert_eq!(h.render_frame(false).pixel(10, 10), 0xFF0000);
        // The X-Mas demo turns Super Hi-Res off for about a millisecond each frame, below the picture.
        h.newvideo = 0x01;
        beam_to(&mut h, FRAME_END + 4, 0);
        assert_eq!(
            h.render_frame(false).pixel(10, 10),
            0xFF0000,
            "still the last frame"
        );
        h.newvideo = 0x80;
        beam_to(&mut h, FRAME_END + 8, 0);
        assert_eq!(h.render_frame(false).pixel(10, 10), 0xFF0000);
        // Left off for a whole frame, the Apple II picture takes over.
        h.newvideo = 0x01;
        h.slow_ram[0x400..0x800].fill(0xA0);
        for line in FRAME_END..FRAME_END + 270 {
            beam_to(&mut h, line, ACTIVE_START + 1);
        }
        assert_ne!(h.render_frame(false).pixel(10, 10), 0xFF0000);
    }

    #[test]
    fn a_palette_change_part_way_down_shows_from_that_line() {
        let mut h = shr();
        h.slow_ram[0x1_2000..0x1_2000 + 160 * 200].fill(0x11); // colour 1 everywhere
        set_colour1(&mut h, 0x0F00); // red
        beam_to(&mut h, DISPLAY_START, 0);
        beam_to(&mut h, DISPLAY_START + 100, 0); // lines 0..99 drawn red
        set_colour1(&mut h, 0x000F); // blue for the rest
        beam_to(&mut h, FRAME_END + 1, 0);
        let f = h.render_frame(false);
        assert_eq!(
            f.pixel(10, 2 * 99),
            0xFF0000,
            "line 99 was drawn before the change"
        );
        assert_eq!(f.pixel(10, 2 * 100), 0x0000FF, "line 100 after it");
    }

    #[test]
    fn a_palette_write_in_the_middle_of_a_line_splits_it() {
        let mut h = shr();
        h.slow_ram[0x1_2000..0x1_2000 + 160 * 200].fill(0x11);
        set_colour1(&mut h, 0x0F00);
        beam_to(&mut h, DISPLAY_START, 0);
        beam_to(&mut h, DISPLAY_START + 5, ACTIVE_START + ACTIVE_TICKS / 2);
        set_colour1(&mut h, 0x000F);
        beam_to(&mut h, FRAME_END + 1, 0);
        let f = h.render_frame(false);
        assert_eq!(
            f.pixel(100, 10),
            0xFF0000,
            "left half drawn before the write"
        );
        assert_eq!(f.pixel(600, 10), 0x0000FF, "right half after it");
    }

    #[test]
    fn every_character_code_has_a_glyph_and_flash_or_inverse_follows_the_set() {
        let mut h = hw();
        for alt in [false, true] {
            h.sw.altchar = alt;
            for code in 0..=255u8 {
                for fy in 0..8 {
                    let (bits, _) = h.glyph_row(code, fy, false);
                    assert_eq!(bits & 0x80, 0, "code {code:02X} row {fy} fits seven pixels");
                }
            }
        }
        h.sw.altchar = false;
        assert!(!h.glyph_row(0x41, 0, false).1 && h.glyph_row(0x01, 0, false).1);
        assert!(
            h.glyph_row(0x41, 0, true).1,
            "flashing letters invert on the flash half"
        );
        h.sw.altchar = true;
        assert!(
            !h.glyph_row(0x41, 0, true).1,
            "no flash with the alternate set"
        );
        assert_eq!(
            h.glyph_row(0x41, 0, false).0,
            0x7F,
            "MouseText shows as a block"
        );
        assert_eq!(h.glyph_row(0x7F, 0, false), (0x7F, false));
        assert_eq!(
            h.glyph_row(0xC1, 0, false),
            h.glyph_row(0x41 | 0x80, 0, false)
        );
    }

    #[test]
    fn double_lores_uses_both_banks_and_rotates_the_auxiliary_nibble() {
        let mut h = hw();
        h.sw.text = false;
        h.sw.hires = false;
        h.sw.col80 = true;
        h.sw.an[3] = false;
        h.slow_ram[0x400] = 0x01; // main, first column pair
        h.slow_ram[0x1_0400] = 0x08; // auxiliary
        let f = h.render_frame(false);
        // The first 7-dot cell is auxiliary's nibble 8 rotated to 1, the next main's nibble 1.
        assert_eq!(apple_px(&f, 0, 0), APPLE_COLORS[1]);
        assert_eq!(apple_px(&f, 7, 0), APPLE_COLORS[1]);
        assert_eq!(apple_px(&f, 14, 0), APPLE_COLORS[0]);
    }

    #[test]
    fn composite_double_hires_decodes_the_dots_instead_of_taking_nibbles() {
        let mut h = hw();
        h.sw.text = false;
        h.sw.hires = true;
        h.sw.col80 = true;
        h.sw.an[3] = false;
        for col in 0..40 {
            h.slow_ram[0x2000 + col] = 0x2B;
            h.slow_ram[0x1_2000 + col] = 0x16;
        }
        let rgb = h.render_frame(false);
        h.ntsc = true;
        let composite = h.render_frame(false);
        let differing = (0..560).filter(|&x| apple_px(&rgb, x, 0) != apple_px(&composite, x, 0));
        assert!(differing.count() > 100);
        // Black stays black: with nothing lit there is no colour at all.
        h.slow_ram[0x2000..0x2028].fill(0);
        h.slow_ram[0x1_2000..0x1_2028].fill(0);
        let blank = h.render_frame(false);
        assert_eq!(apple_px(&blank, 100, 0), 0);
    }

    #[test]
    fn super_hires_640_mode_and_fill_mode() {
        let mut h = hw();
        h.newvideo = 0xC1;
        // Palette 0: colours 0..15 distinct; line 0 is 640 mode, line 1 fill mode, line 2 plain.
        for i in 0..16usize {
            let v = (i as u16) * 0x111;
            h.slow_ram[0x1_9E00 + i * 2] = v as u8;
            h.slow_ram[0x1_9E00 + i * 2 + 1] = (v >> 8) as u8;
        }
        h.slow_ram[0x1_9D00] = 0x80;
        h.slow_ram[0x1_9D01] = 0x20;
        h.slow_ram[0x1_2000] = 0b00_01_10_11; // four 2-bit pixels in the first byte
        h.slow_ram[0x1_2000 + 160] = 0x30; // colour 3, then 0 (filled with 3)
        let f = h.render_frame(false);
        let px = |x: usize, line: usize| f.pixel(x, line * 2);
        let colours: Vec<u32> = (0..4).map(|p| px(p, 0)).collect();
        assert!(
            colours.windows(2).all(|w| w[0] != w[1]),
            "640 mode: four different dots"
        );
        assert_eq!(px(4, 1), px(6, 1), "fill mode repeats the last colour");
        assert_ne!(px(0, 1), 0);
    }

    #[test]
    fn a_supplied_character_generator_replaces_the_font_and_supplies_mouse_text() {
        let mut h = hw();
        let builtin = h.glyph_row(0xC1, 1, false).0;
        let mut bytes = vec![0u8; super::super::font::CHARROM_SIZE];
        bytes[0x41 * 8 + 1] = 0x55;
        bytes[(128 + 2) * 8 + 4] = 0x2A;
        assert!(!h.set_chargen(&bytes[1..]), "a wrong-sized file is refused");
        assert_eq!(h.glyph_row(0xC1, 1, false).0, builtin);
        assert!(h.set_chargen(&bytes));
        assert_eq!(h.glyph_row(0xC1, 1, false), (0x55, false));
        assert_eq!(
            h.glyph_row(0x01, 1, false),
            (0x55, true),
            "inverse uses the same glyph"
        );
        h.sw.altchar = true;
        assert_eq!(
            h.glyph_row(0x42, 4, false),
            (0x2A, false),
            "MouseText comes from its own glyphs"
        );
        assert_eq!(h.glyph_row(0x7F, 0, false), (0x7F, false));
    }

    /// The raw frame pixel at (`x`, `y`) of the whole `WIDTH` x `HEIGHT` frame, border included.
    fn raw(f: &Frame, x: usize, y: usize) -> u32 {
        f.pixels[y * WIDTH + x]
    }

    #[test]
    fn the_frame_is_the_picture_with_a_border_all_round() {
        assert_eq!((WIDTH, HEIGHT), (720, 480));
        assert_eq!(BORDER_X + PICTURE_WIDTH + BORDER_X, WIDTH);
        assert_eq!(BORDER_Y + PICTURE_HEIGHT + BORDER_Y, HEIGHT);
        let mut h = hw();
        h.border = 0x0C;
        h.border_log.push((1, 0x0C));
        let f = h.render_frame(false);
        assert_eq!(f.pixels.len(), WIDTH * HEIGHT);
        // The picture's corner is inside the border: Frame::pixel counts from there.
        assert_eq!(f.pixel(0, 0), raw(&f, BORDER_X, BORDER_Y));
        assert_eq!(raw(&f, 0, 0), APPLE_COLORS[12], "the border corner");
        assert_eq!(raw(&f, WIDTH - 1, HEIGHT - 1), APPLE_COLORS[12]);
    }

    #[test]
    fn border_writes_during_the_beams_pass_colour_the_pixels_it_was_drawing() {
        let mut h = shr();
        h.slow_ram[0x1_2000..0x1_2000 + 160 * 200].fill(0x11);
        beam_to(&mut h, DISPLAY_START, 0);
        // On scan line 210 (in the bottom border), colour 4 from before the line's picture time, and colour
        // 15 from pixel 360 (a pixel is 7/8 of a tick).
        let base = 210 * TICKS_PER_LINE + ACTIVE_START;
        h.time = base - 100;
        h.log_border(4);
        h.time = base + (360 - BORDER_X as u64) * 7 / 8;
        h.log_border(15);
        h.time = 214 * TICKS_PER_LINE;
        h.log_border(1);
        beam_to(&mut h, FRAME_END + 1, 0);
        let f = h.render_frame(false);
        let y = (210 + BORDER_LINES - DISPLAY_START) as usize * 2;
        assert_eq!(raw(&f, 0, y), APPLE_COLORS[4]);
        assert_eq!(raw(&f, 359, y), APPLE_COLORS[4]);
        assert_eq!(raw(&f, 360, y), APPLE_COLORS[15]);
        assert_eq!(
            raw(&f, WIDTH - 1, y + 1),
            APPLE_COLORS[15],
            "both rows of the line"
        );
        assert_eq!(
            raw(&f, 100, y + 2),
            APPLE_COLORS[15],
            "the next line starts with it still on"
        );
        let y214 = y + 8;
        assert_eq!(
            raw(&f, 100, y214),
            APPLE_COLORS[1],
            "changed at the start of line 214"
        );
    }

    #[test]
    fn the_side_borders_of_a_picture_line_show_the_border_as_the_beam_passed_them() {
        let mut h = shr();
        h.slow_ram[0x1_2000..0x1_2000 + 160 * 200].fill(0x11);
        set_colour1(&mut h, 0x0F00);
        beam_to(&mut h, DISPLAY_START, 0);
        h.time = (DISPLAY_START + 100) * TICKS_PER_LINE;
        h.log_border(9);
        beam_to(&mut h, FRAME_END + 1, 0);
        let f = h.render_frame(false);
        let y_of = |row: u64| (BORDER_Y as u64 + row * 2) as usize;
        assert_eq!(
            raw(&f, 5, y_of(50)),
            APPLE_COLORS[0],
            "left border before the change"
        );
        assert_eq!(raw(&f, WIDTH - 5, y_of(50)), APPLE_COLORS[0]);
        assert_eq!(
            raw(&f, 5, y_of(150)),
            APPLE_COLORS[9],
            "left border after it"
        );
        assert_eq!(raw(&f, WIDTH - 5, y_of(150)), APPLE_COLORS[9]);
        assert_eq!(
            raw(&f, BORDER_X + 10, y_of(150)),
            0xFF0000,
            "the picture is not border"
        );
    }

    #[test]
    fn an_apple_ii_picture_has_the_border_colour_round_it_in_the_frame() {
        let mut h = hw();
        h.sw.text = true;
        h.slow_ram[0x400..0x800].fill(0xA0);
        h.border_log.clear();
        h.border_log.push((0, 6));
        h.border = 6;
        // Run a whole frame of the Apple II display, then render it.
        for line in 0..FRAME_END + 2 {
            beam_to(&mut h, line, ACTIVE_START + 1);
        }
        let f = h.render_frame(false);
        let y = BORDER_Y + 4 * 2 + 1; // the picture's own top: row 4 is the first Apple II line
        assert_eq!(
            raw(&f, BORDER_X + 10, BORDER_Y + 2),
            APPLE_COLORS[6],
            "above the 192 lines"
        );
        assert_eq!(
            raw(&f, BORDER_X + 5, y),
            APPLE_COLORS[6],
            "left of the 560 pixels"
        );
        assert_eq!(
            raw(&f, BORDER_X + APPLE_X + 100, y),
            APPLE_COLORS[0],
            "text background"
        );
        assert_eq!(
            raw(&f, BORDER_X + PICTURE_WIDTH - 5, y),
            APPLE_COLORS[6],
            "right of them"
        );
    }

    #[test]
    fn the_border_log_ignores_repeats_and_forgets_old_changes_but_keeps_the_colour_in_force() {
        let mut h = hw();
        h.time = 100;
        h.log_border(0); // already colour 0
        assert_eq!(h.border_log.len(), 1);
        h.log_border(3);
        h.log_border(3);
        assert_eq!(h.border_log, [(0, 0), (100, 3)]);
        for i in 0..9000u64 {
            h.time = 200 + i * 1000;
            h.log_border((i % 2) as u8 + 5);
        }
        assert!(h.border_log.len() < 9000, "pruned");
        // Nothing is dropped from the last four frames, and the oldest kept entry gives the colour
        // in force when they began.
        assert!(h.border_log.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(h.border_log.last().unwrap().0, 200 + 8999 * 1000);
        assert!(h.border_log.len() > 100);
    }
}
