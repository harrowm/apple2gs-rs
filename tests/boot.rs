//! Boot the real ROM 03 and look at the screen. The ROM is the oracle for our hardware model:
//! if these pass, the memory map, ADB, clock, IWM and sound-RAM interfaces are right enough.

mod common;

#[test]
fn rom3_prints_its_banner() {
    let Some(gs) = common::boot(1.5) else { return };
    let screen = gs.hw.text_page1().join("\n");
    assert!(
        screen.contains("Copyright Apple Computer, Inc. 1977-1989"),
        "{screen}"
    );
    assert!(screen.contains("ROM Version  3"), "{screen}");
}

#[test]
fn rom3_with_no_disk_asks_to_check_the_startup_device() {
    let Some(gs) = common::boot(5.0) else { return };
    let screen = gs.hw.text_page1().join("\n");
    assert!(screen.contains("Check startup device!"), "{screen}");
}

#[test]
fn the_startup_beep_reaches_the_audio_output() {
    let Some(mut gs) = common::boot(3.0) else {
        return;
    };
    let audio = gs.take_audio();
    assert!(
        audio.len() > 100_000,
        "about 3 s at 48 kHz, got {}",
        audio.len()
    );
    let loud = audio.iter().filter(|s| s.abs() > 0.1).count();
    assert!(loud > 1000, "the ROM's beep toggles the speaker: {loud}");
}

#[test]
fn the_rom_has_tested_sound_ram() {
    let Some(gs) = common::boot(3.0) else { return };
    // The ROM's self test writes patterns through the Sound GLU into all 64 KB of sound RAM.
    assert!(gs.hw.sound.ram.iter().any(|&b| b != 0));
}

#[test]
fn a_state_saved_mid_boot_resumes_identically_on_a_fresh_machine() {
    let Some(mut a) = common::boot(2.0) else {
        return;
    };
    let state = a.save_state().unwrap();
    assert!(state.len() < 4_000_000, "state is {} bytes", state.len());
    let secs = |s: f64| (s * apple2gs_rs::machine::clock::MASTER_HZ) as u64;
    a.run_ticks(secs(1.0));

    let mut b = apple2gs_rs::machine::Gs::new(common::rom3().unwrap(), 1024).unwrap();
    b.load_state(&state).unwrap();
    b.run_ticks(secs(1.0));
    assert_eq!(a.hw.time, b.hw.time);
    assert_eq!(a.cpu.regs.pc24(), b.cpu.regs.pc24());
    assert_eq!(
        a.hw.render_frame(false).pixels,
        b.hw.render_frame(false).pixels
    );
}
