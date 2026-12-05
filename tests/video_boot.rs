//! The ROM's start screen, rendered: checks that the display shows the border, text and a lit pixel.
mod common;

#[test]
fn rom3_start_screen_renders_text_on_the_text_background() {
    let Some(gs) = common::boot(1.6) else { return };
    let frame = gs.hw.render_frame(false);
    assert_eq!(gs.hw.video_mode(), apple2gs_rs::machine::video::Mode::Text);
    let colours: std::collections::HashSet<u32> = frame.pixels.iter().copied().collect();
    assert!(colours.len() >= 2, "text and background colours");
    // Some text pixels land in the bottom half, where the copyright lines are.
    let fg = apple2gs_rs::machine::video::APPLE_COLORS[(gs.hw.tbcolor >> 4) as usize];
    let lit = frame.pixels
        [apple2gs_rs::machine::video::HEIGHT / 2 * apple2gs_rs::machine::video::WIDTH..]
        .iter()
        .filter(|&&p| p == fg)
        .count();
    assert!(lit > 200, "{lit}");
}
