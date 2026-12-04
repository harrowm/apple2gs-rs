//! Memory-map tests: which physical byte does a logical address reach?
//! These use a synthetic ROM so they run without Apple's.

use apple2gs_rs::machine::{Hw, clock};
use m65c816::Bus;

/// A 256 KB ROM whose every byte is `(address & 0xFF) ^ 0x5A`, so reads identify themselves.
fn hw() -> Hw {
    let rom: Vec<u8> = (0..0x40000u32).map(|i| (i as u8) ^ 0x5A).collect();
    Hw::new(rom, 1024).unwrap()
}

fn io(hw: &mut Hw, reg: u16) {
    hw.read(0x00_C000 + reg as u32);
}

#[test]
fn rom_is_in_the_top_banks_and_ram_below() {
    let mut h = hw();
    assert_eq!(h.read(0xFF_0001), 0x01 ^ 0x5A);
    assert_eq!(h.read(0xFC_0002), 0x02 ^ 0x5A);
    h.write(0x0F_1234, 0x42);
    assert_eq!(h.read(0x0F_1234), 0x42);
    // Banks between RAM and ROM are empty: a read returns the last byte on the bus.
    h.read(0x0F_1234);
    assert_eq!(h.read(0x80_0000), 0x42);
    h.write(0xFF_0001, 0x99); // ROM ignores writes
    assert_eq!(h.read(0xFF_0001), 0x01 ^ 0x5A);
}

#[test]
fn language_card_rom_then_ram() {
    let mut h = hw();
    // Power-on: $D000-$FFFF reads the ROM (the top bank's copy).
    assert_eq!(h.read(0x00_D012), 0x12 ^ 0x5A);
    io(&mut h, 0x83);
    io(&mut h, 0x83); // read RAM, write RAM, bank 2
    h.write(0x00_D012, 0xAA);
    h.write(0x00_E000, 0xBB);
    assert_eq!(h.read(0x00_D012), 0xAA);
    assert_eq!(h.read(0x00_E000), 0xBB);
    // Bank 1 of $D000 is separate.
    io(&mut h, 0x8B);
    io(&mut h, 0x8B);
    assert_ne!(h.read(0x00_D012), 0xAA);
    h.write(0x00_D012, 0xCC);
    io(&mut h, 0x83);
    assert_eq!(h.read(0x00_D012), 0xAA);
    // Bank 2 lives under the I/O window in the same physical bank.
    assert_eq!(h.peek_ram(0x00_C012), 0xAA);
    // Read ROM again.
    io(&mut h, 0x82);
    assert_eq!(h.read(0x00_E000), 0x5A);
}

#[test]
fn aux_switches_redirect_bank_00_but_not_bank_01() {
    let mut h = hw();
    h.write(0x00_1000, 0x11);
    h.write(0x01_1000, 0x22);
    h.write(0x00_C003, 0); // RAMRD on
    assert_eq!(h.read(0x00_1000), 0x22, "main view now reads aux");
    assert_eq!(h.read(0x01_1000), 0x22, "bank 1 is always bank 1");
    h.write(0x00_C005, 0); // RAMWRT on
    h.write(0x00_1000, 0x33);
    assert_eq!(h.peek_ram(0x01_1000), 0x33);
    assert_eq!(h.peek_ram(0x00_1000), 0x11);
    h.write(0x00_C002, 0);
    h.write(0x00_C004, 0);
    assert_eq!(h.read(0x00_1000), 0x11);
}

#[test]
fn altzp_moves_zero_page_stack_and_language_card() {
    let mut h = hw();
    h.write(0x00_0010, 1);
    h.write(0x00_C009, 0); // ALTZP on
    h.write(0x00_0010, 2);
    assert_eq!(h.peek_ram(0x00_0010), 1);
    assert_eq!(h.peek_ram(0x01_0010), 2);
    // Below $200 only; $0200 is not affected.
    h.write(0x00_0200, 3);
    assert_eq!(h.peek(0x00_0200), 3);
}

#[test]
fn store80_page2_selects_aux_for_display_pages() {
    let mut h = hw();
    h.write(0x00_C001, 0); // 80STORE
    h.write(0x00_C055, 0); // PAGE2
    h.write(0x00_0400, 0x77);
    assert_eq!(h.peek(0x01_0400), 0x77);
    h.write(0x00_0800, 0x78); // not a display page: RAMWRT decides, which is off
    assert_eq!(h.peek(0x00_0800), 0x78);
    // Hi-res only counts with the HIRES switch.
    h.write(0x00_2000, 0x01);
    assert_eq!(h.peek(0x00_2000), 0x01);
    h.write(0x00_C057, 0);
    h.write(0x00_2000, 0x02);
    assert_eq!(h.peek(0x01_2000), 0x02);
}

#[test]
fn shadowing_copies_writes_into_the_slow_banks() {
    let mut h = hw();
    h.write(0x00_C035, 0); // all shadowing on
    h.write(0x00_0400, 0x41);
    assert_eq!(h.peek(0x00_0400), 0x41);
    assert_eq!(h.peek(0xE0_0400), 0x41);
    h.write(0x01_4000, 0x42);
    assert_eq!(h.peek(0xE1_4000), 0x42);
    h.write(0x00_C035, 0x01); // inhibit text page 1
    h.write(0x00_0400, 0x43);
    assert_eq!(h.peek(0xE0_0400), 0x41);
    // Reads are never redirected: bank 0 reads bank 0.
    h.write(0xE0_0401, 0x55);
    assert_eq!(h.peek(0x00_0401), 0x00);
}

#[test]
fn iolc_inhibit_turns_io_into_plain_ram() {
    let mut h = hw();
    h.write(0x00_C035, 0x40);
    h.write(0x00_C030, 0x12);
    assert_eq!(h.read(0x00_C030), 0x12);
    h.write(0x01_E123, 0x34);
    assert_eq!(h.read(0x01_E123), 0x34, "no language card either");
    // The slow banks are unaffected by the bit: $C035 is still the Shadow register there.
    assert_eq!(h.read(0xE0_C035), 0x40);
}

#[test]
fn state_register_mirrors_the_switches() {
    let mut h = hw();
    h.write(0x00_C009, 0);
    h.write(0x00_C003, 0);
    assert_eq!(h.read(0x00_C068) & 0xA0, 0xA0);
    h.write(0x00_C068, 0);
    assert_eq!(h.read(0x00_C016) & 0x80, 0);
}

#[test]
fn internal_slot_rom_and_the_c8_latch() {
    let mut h = hw();
    // Slot 6 uses the internal ROM until the slot register selects a card (there is none).
    assert_eq!(h.read(0x00_C600), 0x5A);
    h.write(0x00_C02D, 1 << 6);
    h.write(0x00_C007, 0); // INTCXROM on overrides the slot register
    assert_eq!(h.read(0x00_C600), 0x5A);
    h.write(0x00_C006, 0);
    // $C800 is not internal ROM until $C3xx is touched with SLOTC3ROM off, and until $CFFF.
    h.write(0x00_C02D, 0);
    h.write(0x00_C00B, 0); // SLOTC3ROM on: slot 3 has the card ROM (nothing there)
    assert_ne!(h.read(0x00_C800), 0x5A);
    h.write(0x00_C00A, 0); // SLOTC3ROM off: internal firmware
    h.read(0x00_C300);
    assert_eq!(h.read(0x00_C801), 0x01 ^ 0x5A);
    h.read(0x00_CFFF);
    assert_ne!(h.read(0x00_C801), 0x01 ^ 0x5A);
}

#[test]
fn timing_fast_ram_is_5_ticks_and_slow_memory_waits_for_the_slow_clock() {
    let mut h = hw();
    h.refresh_due = u64::MAX; // measure the bare cycle times, without refresh stalls
    let t0 = h.time;
    h.read(0x00_1000);
    assert_eq!(h.time - t0, clock::FAST_CYCLE);

    // Slow RAM: the access ends on a slow-cycle boundary, at least one slow cycle after the start.
    let t1 = h.time;
    h.read(0xE0_1000);
    assert_eq!(h.time, clock::slow_access_end(t1));
    assert!(h.time - t1 >= clock::SLOW_CYCLE);

    // I/O is slow, and so is a shadowed write.
    let t2 = h.time;
    h.read(0x00_C030);
    assert_eq!(h.time, clock::slow_access_end(t2));
    let t3 = h.time;
    h.write(0x00_0400, 1);
    assert_eq!(h.time, clock::slow_access_end(t3));
    // A write that is not shadowed is fast.
    let t4 = h.time;
    h.write(0x00_0300, 1);
    assert_eq!(h.time - t4, clock::FAST_CYCLE);
}

#[test]
fn slow_speed_makes_every_cycle_a_slow_cycle() {
    let mut h = hw();
    h.write(0x00_C036, 0x00);
    let t = h.time;
    h.read(0x00_1000);
    assert_eq!(h.time, clock::slow_access_end(t));
}

#[test]
fn fast_ram_refresh_costs_about_nine_percent_and_rom_none() {
    let mut h = hw();
    let t0 = h.time;
    for _ in 0..10_000 {
        h.read(0x00_1000);
    }
    let per = (h.time - t0) as f64 / 10_000.0 / clock::FAST_CYCLE as f64;
    assert!(
        (1.07..1.12).contains(&per),
        "fast RAM: {per:.3} cycles per access"
    );
    // The Hardware Reference: refresh costs RAM programs about 8%.
    let t1 = h.time;
    for _ in 0..10_000 {
        h.read(0xFF_F000);
    }
    assert_eq!(
        h.time - t1,
        10_000 * clock::FAST_CYCLE,
        "ROM cycles overlap refresh"
    );
}

#[test]
fn a_power_cycle_puts_back_a_floppy_the_program_ejected() {
    let mut rom = vec![0u8; 0x40000];
    rom[0x3FFFC] = 0x00;
    rom[0x3FFFD] = 0x02;
    let mut gs = apple2gs_rs::machine::Gs::new(rom, 1024).unwrap();
    let path = std::env::temp_dir().join("a2gs_power_cycle_test.po");
    std::fs::write(&path, vec![0u8; 819_200]).unwrap();
    gs.insert_disk35(&path).unwrap();
    gs.hw.iwm.drives[0].disk = None; // the program ejected it
    assert!(!gs.hw.iwm.has_disk35());
    gs.set_ram_kb(2048).unwrap();
    assert!(
        gs.hw.iwm.has_disk35(),
        "back in the drive after the power cycle"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn paddle_timers_start_at_c070_and_buttons_read_at_c061() {
    let mut h = hw();
    h.gameport.connected = true;
    h.gameport.axes = [200, 0, 0, 0];
    h.gameport.buttons[0] = true;
    assert_eq!(h.read(0x00_C061) & 0x80, 0x80, "button 0 down");
    assert_eq!(h.read(0x00_C062) & 0x80, 0, "button 1 up");
    h.read(0x00_C070); // start the timers
    assert_eq!(h.read(0x00_C064) & 0x80, 0x80, "axis 0 still charging");
    let mut count = 0;
    while h.read(0x00_C064) & 0x80 != 0 {
        count += 1;
        assert!(count < 10_000, "the timer never finished");
    }
    assert!(count > 20, "took a while to time out: {count} reads");
}
