//! The Apple Desktop Bus: the ADB GLU registers and a model of the ADB microcontroller.
//!
//! The CPU sees five registers: the keyboard data register (`$C000`), the mouse data register
//! (`$C024`), the modifier-key register (`$C025`), the command/data register (`$C026`) and the
//! status register (`$C027`). Behind them a microcontroller runs the bus; we model it at the
//! command level rather than the bit level: a command byte, its parameter bytes, then its
//! response bytes, all instantaneous.
//!
//! The microcontroller's command set is documented in the Firmware Reference, not the Hardware
//! Reference, so the parameter counts below come from watching what the ROM sends. *(verify)*

use std::collections::VecDeque;

/// Status register bits.
pub mod status {
    pub const MOUSE_FULL: u8 = 0x80;
    pub const MOUSE_IRQ_EN: u8 = 0x40;
    pub const DATA_FULL: u8 = 0x20;
    pub const DATA_IRQ_EN: u8 = 0x10;
    pub const KEY_FULL: u8 = 0x08;
    pub const KEY_IRQ_EN: u8 = 0x04;
    pub const MOUSE_X: u8 = 0x02;
    pub const CMD_FULL: u8 = 0x01;
}

/// The ADB GLU and microcontroller.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Adb {
    /// Bytes the micro has for the CPU to read from `$C026`.
    responses: VecDeque<u8>,
    /// Machine time (master clock ticks) at which the byte at the head of `responses` reaches the
    /// data register: the micro answers after a delay, one byte at a time.
    ready_at: u64,
    /// The machine time the CPU side last reported.
    now: u64,
    /// The command being assembled and how many parameter bytes it still needs.
    command: Option<(u8, Vec<u8>, usize)>,
    /// Enable bits of the status register (the read/write ones).
    enables: u8,
    /// Keyboard data register: bit 7 is the strobe.
    key: u8,
    /// Keys typed before the program read the previous one; each appears when the strobe is cleared.
    typed_ahead: VecDeque<u8>,
    /// Modifier register.
    pub modifiers: u8,
    /// Is a key currently held (the "any key down" flag)?
    pub any_key_down: bool,
    /// Game-port buttons / Apple keys: `$C061` (open apple), `$C062` (option), `$C063`.
    pub buttons: [bool; 3],
    /// Mouse bytes waiting: first Y then X.
    mouse: VecDeque<u8>,
    /// Movement the host has reported that has not yet been turned into mouse bytes. The micro
    /// reports at most +/-63 per axis per pair of bytes, so a fast flick takes several pairs.
    pending_dx: i32,
    pending_dy: i32,
    /// Is the mouse button held? A change is reported even with no movement.
    mouse_down: bool,
    button_dirty: bool,
    /// The micro's mode byte (`Set modes`/`Clear modes`).
    mode: u8,
    /// Commands the model does not know yet (for bring-up).
    pub unknown_commands: Vec<u8>,
    /// A dump of the microcontroller's ROM, if the user supplied one (see `load_micro_rom`).
    #[serde(skip)]
    micro_rom: Option<Vec<u8>>,
}

/// Delay from a command being accepted to its first response byte, and between response bytes, in
/// master clock ticks (about 0.5 ms and 0.1 ms). The ROM sends a command with interrupts masked
/// and then polls for the answer with them masked; an answer that is there at once would be taken
/// by the interrupt handler as soon as the send routine returns. *(verify)*
const FIRST_BYTE_DELAY: u64 = 7_159;
const NEXT_BYTE_DELAY: u64 = 1_432;

/// Bit 0 of the micro's mode byte: set, it stops polling the keyboard and mouse into the latches.
const MODE_AUTOPOLL_OFF: u8 = 0x01;
/// The first byte of a keyboard service request, as read from `$C026`. *(verify)*
const SRQ_KEYBOARD: u8 = 0x08;
/// Most response bytes kept waiting; keys beyond it are lost, as an unserviced micro's queue is.
const MAX_QUEUED_RESPONSES: usize = 32;

/// Parameter bytes each microcontroller command takes, and what it answers.
fn command_shape(cmd: u8) -> Option<(usize, &'static [u8])> {
    Some(match cmd {
        0x00..=0x03 => (0, &[]),
        0x04 | 0x05 => (1, &[]),
        0x06 => (3, &[]),
        0x07 => (8, &[]),
        0x08 => (2, &[]),
        // Read microcontroller memory: the answer depends on the address, see `read_micro`.
        0x09 | 0x0A => (2, &[]),
        0x0B => (0, &[6]),
        // The ROM's own microcontroller self-test sends this first and takes the byte as the micro's
        // version: 6 or more means the ROM 03 micro, whose ROM starts at `$1000`. *(verify)*
        0x0D => (0, &[6]),
        // Available character sets: the ROM reads one byte. *(verify)*
        0x0C => (0, &[0x00]),
        0x0E | 0x10 => (0, &[]),
        0x0F => (1, &[]),
        _ => return None,
    })
}

impl Adb {
    /// A key press arrives from the host keyboard: `ascii` as the Apple II keyboard register sees it.
    /// A key typed while the previous one is still unread waits its turn instead of replacing it.
    ///
    /// While bit 0 of the micro's mode byte is set, keyboard autopoll is off and the key does not reach
    /// the latch: it is queued as a keyboard service request for the interrupt handler to fetch from
    /// `$C026` (`SRQ_KEYBOARD`, then the key). `Clear modes` with bit 0 turns autopoll back on. *(verify)*
    pub fn key_down(&mut self, ascii: u8) {
        self.any_key_down = true;
        if self.mode & MODE_AUTOPOLL_OFF != 0 {
            if self.responses.len() + 2 <= MAX_QUEUED_RESPONSES {
                self.queue_response(&[SRQ_KEYBOARD, ascii & 0x7F]);
            }
            return;
        }
        if self.key & 0x80 == 0 {
            self.key = ascii | 0x80;
        } else if self.typed_ahead.len() < 32 {
            self.typed_ahead.push_back(ascii | 0x80);
        }
    }

    pub fn key_up(&mut self) {
        self.any_key_down = false;
    }

    /// `$C000`: the keyboard data register.
    pub fn read_key(&self) -> u8 {
        self.key
    }

    /// `$C010`: read returns the any-key-down flag with the key code and clears the strobe.
    pub fn clear_strobe(&mut self) -> u8 {
        let v = (self.any_key_down as u8) << 7 | self.key & 0x7F;
        self.key &= 0x7F;
        if let Some(next) = self.typed_ahead.pop_front() {
            self.key = next;
        }
        v
    }

    /// `$C024`: mouse data. Reads alternate Y then X.
    pub fn read_mouse(&mut self) -> u8 {
        let v = self.mouse.pop_front().unwrap_or(0x80);
        self.mouse_fill();
        v
    }

    /// The host mouse moved by (`dx`, `dy`) counts (right and down are positive).
    pub fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.pending_dx += dx;
        self.pending_dy += dy;
        self.mouse_fill();
    }

    /// True when every queued mouse movement has been read by the CPU.
    pub fn mouse_idle(&self) -> bool {
        self.mouse.is_empty() && self.pending_dx == 0 && self.pending_dy == 0
    }

    /// The host mouse button went down or up.
    pub fn mouse_button(&mut self, down: bool) {
        if down != self.mouse_down {
            self.mouse_down = down;
            self.button_dirty = true;
            self.mouse_fill();
        }
    }

    /// When the CPU has taken the last pair, queue the next from the pending movement.
    ///
    /// Each byte is: bit 7 = 1 when the button is *up*; bits 6-0 a signed 7-bit delta. X comes first.
    /// Moving up or left is negative, down or right positive (screen coordinates).
    fn mouse_fill(&mut self) {
        if !self.mouse.is_empty() {
            return;
        }
        if self.pending_dx == 0 && self.pending_dy == 0 && !self.button_dirty {
            return;
        }
        let dy = self.pending_dy.clamp(-64, 63);
        let dx = self.pending_dx.clamp(-64, 63);
        self.pending_dy -= dy;
        self.pending_dx -= dx;
        self.button_dirty = false;
        let button = (!self.mouse_down as u8) << 7;
        // The ROM's own reader (FE:B1E1) takes the first byte, read while status bit 1 is clear, as X
        // and the second, read while bit 1 is set, as Y -- the reverse of the Hardware Reference text.
        self.mouse.push_back(button | (dx as u8 & 0x7F));
        self.mouse.push_back(button | (dy as u8 & 0x7F));
    }

    /// `$C026` read: the next response byte (or the last status if nothing is waiting).
    pub fn read_data(&mut self) -> u8 {
        if !self.data_ready() {
            return 0;
        }
        self.ready_at = self.now + NEXT_BYTE_DELAY;
        self.responses.pop_front().unwrap_or(0)
    }

    /// Tell the ADB what time it is (master clock ticks), so responses can arrive after a delay.
    pub fn set_time(&mut self, now: u64) {
        self.now = now;
    }

    /// Supply a dump of the microcontroller's ROM: 4096 bytes for `$1000-$1FFF` (ROM 03) or 3072 for
    /// `$1400-$1FFF`. Without one, `read_micro` makes up contents that pass the ROM's own check.
    pub fn load_micro_rom(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() == 4096 || bytes.len() == 3072 {
            self.micro_rom = Some(bytes.to_vec());
            true
        } else {
            false
        }
    }

    /// One byte of the microcontroller's address space (`$0000-$1FFF`; higher addresses wrap).
    /// RAM and ports read 0. The ROM is the user's dump if there is one; otherwise it is all zero
    /// but the first word, which is chosen so that the ROM's self-test sum comes out right: that
    /// test adds up the 16-bit words of the micro's ROM from `$1000` and expects `$2672`. *(verify)*
    fn read_micro(&self, address: u16) -> u8 {
        let a = usize::from(address & 0x1FFF);
        match &self.micro_rom {
            Some(rom) => (a + rom.len())
                .checked_sub(0x2000)
                .and_then(|i| rom.get(i))
                .copied()
                .unwrap_or(0),
            None => match a {
                0x1000 => 0x72,
                0x1001 => 0x26,
                _ => 0,
            },
        }
    }

    /// Queue bytes for the CPU to read from `$C026`, the first arriving after the micro's delay.
    fn queue_response(&mut self, bytes: &[u8]) {
        if self.responses.is_empty() {
            self.ready_at = self.now + FIRST_BYTE_DELAY;
        }
        self.responses.extend(bytes.iter().copied());
    }

    fn data_ready(&self) -> bool {
        !self.responses.is_empty() && self.now >= self.ready_at
    }

    /// `$C026` write: a command or a parameter byte.
    pub fn write_data(&mut self, value: u8) {
        match self.command.take() {
            Some((cmd, mut params, need)) => {
                params.push(value);
                if params.len() == need {
                    self.finish(cmd, &params);
                } else {
                    self.command = Some((cmd, params, need));
                }
            }
            None => match command_shape(value) {
                Some((0, _)) => self.finish(value, &[]),
                Some((n, _)) => self.command = Some((value, Vec::new(), n)),
                None => {
                    // ADB device commands are forwarded to devices; none are attached yet, so the
                    // micro reports "no response".
                    self.unknown_commands.push(value);
                }
            },
        }
    }

    fn finish(&mut self, cmd: u8, params: &[u8]) {
        if cmd == 0x09 || cmd == 0x0A {
            let byte = self.read_micro(u16::from(params[0]) | u16::from(params[1]) << 8);
            self.queue_response(&[byte]);
            return;
        }
        match cmd {
            0x04 => self.mode |= params[0],
            0x05 => self.mode &= !params[0],
            0x0F => self.key_down(params[0] & 0x7F),
            _ => {}
        }
        if let Some((_, answer)) = command_shape(cmd)
            && !answer.is_empty()
        {
            self.queue_response(answer);
        }
    }

    /// `$C027` read.
    pub fn read_status(&mut self) -> u8 {
        let mut s = self.enables;
        if !self.mouse.is_empty() {
            s |= status::MOUSE_FULL;
            // Bit 1 is clear for the first byte of a pair and set for the second.
            if self.mouse.len() % 2 == 1 {
                s |= status::MOUSE_X;
            }
        }
        if self.data_ready() {
            s |= status::DATA_FULL;
        }
        if self.key & 0x80 != 0 {
            s |= status::KEY_FULL;
        }
        s
    }

    /// `$C027` write: only the three interrupt-enable bits are writable.
    pub fn write_status(&mut self, value: u8) {
        self.enables = value & (status::MOUSE_IRQ_EN | status::DATA_IRQ_EN | status::KEY_IRQ_EN);
    }

    /// Is the ADB asking for an interrupt?
    pub fn irq(&self) -> bool {
        let s = self.read_status_const();
        (s & status::MOUSE_FULL != 0 && s & status::MOUSE_IRQ_EN != 0)
            || (s & status::DATA_FULL != 0 && s & status::DATA_IRQ_EN != 0)
            || (s & status::KEY_FULL != 0 && s & status::KEY_IRQ_EN != 0)
    }

    fn read_status_const(&self) -> u8 {
        let mut s = self.enables;
        if !self.mouse.is_empty() {
            s |= status::MOUSE_FULL;
        }
        if self.data_ready() {
            s |= status::DATA_FULL;
        }
        if self.key & 0x80 != 0 {
            s |= status::KEY_FULL;
        }
        s
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mouse_bytes_are_x_then_y_with_button_up_in_bit_7() {
        let mut a = Adb::default();
        a.mouse_move(5, -3);
        assert_ne!(a.read_status() & status::MOUSE_FULL, 0);
        assert_eq!(
            a.read_status() & status::MOUSE_X,
            0,
            "first byte of the pair"
        );
        assert_eq!(a.read_mouse(), 0x80 | 5, "X, button up");
        assert_ne!(
            a.read_status() & status::MOUSE_X,
            0,
            "second byte of the pair"
        );
        assert_eq!(a.read_mouse(), 0x80 | 0x7D, "Y: -3 in 7 bits");
        assert_eq!(a.read_status() & status::MOUSE_FULL, 0, "queue drained");
    }

    #[test]
    fn the_mouse_is_idle_only_once_all_movement_has_been_read() {
        let mut a = Adb::default();
        assert!(a.mouse_idle());
        a.mouse_move(100, 0);
        assert!(!a.mouse_idle());
        for _ in 0..2 {
            a.read_mouse();
            a.read_mouse();
        }
        assert!(a.mouse_idle());
    }

    #[test]
    fn a_fast_flick_arrives_in_pieces_and_a_click_is_reported_without_movement() {
        let mut a = Adb::default();
        a.mouse_move(150, 0);
        let mut total = 0i32;
        for _ in 0..3 {
            let x = a.read_mouse();
            let _y = a.read_mouse();
            total += i32::from((x << 1) as i8 >> 1); // sign-extend 7 bits
        }
        assert_eq!(total, 150);
        a.mouse_button(true);
        assert_eq!(a.read_mouse(), 0x00, "button down clears bit 7");
        assert_eq!(a.read_mouse(), 0x00);
        a.mouse_button(false);
        assert_eq!(a.read_mouse() & 0x80, 0x80);
    }

    #[test]
    fn mouse_data_raises_the_interrupt_only_when_enabled() {
        let mut a = Adb::default();
        a.mouse_move(1, 1);
        assert!(!a.irq());
        a.write_status(status::MOUSE_IRQ_EN);
        assert!(a.irq());
    }
    use super::*;

    #[test]
    fn version_command_answers_in_the_data_register() {
        let mut adb = Adb::default();
        adb.write_data(0x0B);
        assert_eq!(
            adb.read_status() & status::DATA_FULL,
            0,
            "the micro takes a moment"
        );
        adb.set_time(FIRST_BYTE_DELAY);
        assert_ne!(adb.read_status() & status::DATA_FULL, 0);
        assert_eq!(adb.read_data(), 6);
        assert_eq!(adb.read_status() & status::DATA_FULL, 0);
    }

    #[test]
    fn response_bytes_arrive_one_at_a_time_and_the_interrupt_waits_for_them() {
        let mut adb = Adb::default();
        adb.write_status(status::DATA_IRQ_EN);
        adb.write_data(0x0B); // one byte
        adb.write_data(0x0B); // and another behind it
        assert!(!adb.irq(), "nothing yet");
        adb.set_time(FIRST_BYTE_DELAY);
        assert!(adb.irq());
        assert_eq!(adb.read_data(), 6);
        assert_eq!(
            adb.read_status() & status::DATA_FULL,
            0,
            "the second byte is still coming"
        );
        assert_eq!(
            adb.read_data(),
            0,
            "an early read gets nothing and keeps the byte"
        );
        adb.set_time(FIRST_BYTE_DELAY + NEXT_BYTE_DELAY);
        assert_ne!(adb.read_status() & status::DATA_FULL, 0);
        assert_eq!(adb.read_data(), 6);
    }

    #[test]
    fn commands_collect_their_parameters() {
        let mut adb = Adb::default();
        adb.write_data(0x07);
        for i in 0..8 {
            adb.write_data(i);
        }
        // The next byte starts a new command.
        adb.write_data(0x0B);
        adb.set_time(FIRST_BYTE_DELAY);
        assert_eq!(adb.read_data(), 6);
    }

    #[test]
    fn keyboard_strobe() {
        let mut adb = Adb::default();
        adb.key_down(b'A');
        assert_eq!(adb.read_key(), 0xC1);
        assert_ne!(adb.read_status() & status::KEY_FULL, 0);
        assert_eq!(adb.clear_strobe(), 0xC1);
        assert_eq!(adb.read_key(), 0x41);
        adb.key_up();
        assert_eq!(adb.clear_strobe(), 0x41);
    }

    #[test]
    fn interrupt_needs_the_enable_bit() {
        let mut adb = Adb::default();
        adb.key_down(b'A');
        assert!(!adb.irq());
        adb.write_status(status::KEY_IRQ_EN);
        assert!(adb.irq());
        adb.clear_strobe();
        assert!(!adb.irq());
    }

    #[test]
    fn every_command_takes_its_parameters_and_unknown_ones_are_recorded() {
        let mut adb = Adb::default();
        // (command, parameter count): each is complete after exactly that many bytes.
        for (cmd, n) in [
            (0x04u8, 1usize),
            (0x06, 3),
            (0x07, 8),
            (0x08, 2),
            (0x09, 2),
            (0x0A, 2),
            (0x0F, 1),
        ] {
            adb.write_data(cmd);
            for _ in 0..n {
                adb.write_data(0x01);
            }
            assert!(adb.command.is_none(), "{cmd:02X} finished");
        }
        // Commands with no parameters answer at once; some answer with data.
        for cmd in [0x00u8, 0x01, 0x0C, 0x0D, 0x0E, 0x10] {
            adb.write_data(cmd);
        }
        adb.write_data(0xEE);
        assert_eq!(adb.unknown_commands, vec![0xEE]);
        // The data register is full while an answer waits, which the status shows.
        let mut adb = Adb::default();
        adb.write_data(0x0B);
        adb.set_time(FIRST_BYTE_DELAY);
        assert_ne!(adb.read_status() & status::DATA_FULL, 0);
    }

    fn send(adb: &mut Adb, bytes: &[u8]) {
        for &b in bytes {
            adb.write_data(b);
        }
    }

    #[test]
    fn with_autopoll_off_a_key_is_a_service_request_not_a_latch_byte() {
        let mut adb = Adb::default();
        send(&mut adb, &[0x04, 0x01]);
        adb.key_down(b'A');
        assert_eq!(adb.read_key(), 0, "nothing reaches $C000");
        assert_eq!(adb.read_status() & status::KEY_FULL, 0);
        assert_eq!(
            adb.read_status() & status::DATA_FULL,
            0,
            "after the micro's delay only"
        );
        adb.set_time(FIRST_BYTE_DELAY);
        assert_ne!(adb.read_status() & status::DATA_FULL, 0);
        assert_eq!(adb.read_data(), SRQ_KEYBOARD);
        adb.set_time(FIRST_BYTE_DELAY + NEXT_BYTE_DELAY);
        assert_eq!(adb.read_data(), b'A');
        assert_eq!(
            adb.read_status() & status::DATA_FULL,
            0,
            "the request is used up"
        );
    }

    #[test]
    fn a_service_request_raises_the_data_interrupt_when_enabled() {
        let mut adb = Adb::default();
        send(&mut adb, &[0x04, 0x01]);
        adb.write_status(status::DATA_IRQ_EN);
        adb.key_down(b'A');
        assert!(!adb.irq());
        adb.set_time(FIRST_BYTE_DELAY);
        assert!(adb.irq());
    }

    #[test]
    fn clear_modes_turns_autopoll_back_on() {
        let mut adb = Adb::default();
        send(&mut adb, &[0x04, 0x01, 0x05, 0x01]);
        adb.key_down(b'A');
        assert_eq!(adb.read_key(), 0xC1);
        adb.set_time(FIRST_BYTE_DELAY);
        assert_eq!(adb.read_status() & status::DATA_FULL, 0);
    }

    #[test]
    fn other_mode_bits_leave_keys_in_the_latch() {
        let mut adb = Adb::default();
        send(&mut adb, &[0x04, 0x10]);
        adb.key_down(b'A');
        assert_eq!(adb.read_key(), 0xC1);
    }

    #[test]
    fn an_unserviced_request_queue_stops_growing() {
        let mut adb = Adb::default();
        send(&mut adb, &[0x04, 0x01]);
        for _ in 0..100 {
            adb.key_down(b'A');
        }
        assert_eq!(adb.responses.len(), MAX_QUEUED_RESPONSES);
    }

    #[test]
    fn mode_bits_are_set_and_cleared_and_a_key_command_presses_a_key() {
        let mut adb = Adb::default();
        adb.write_data(0x04);
        adb.write_data(0x06);
        assert_eq!(adb.mode, 0x06);
        adb.write_data(0x05);
        adb.write_data(0x02);
        assert_eq!(adb.mode, 0x04);
        adb.write_data(0x0F);
        adb.write_data(0x41);
        assert_eq!(adb.read_key(), 0xC1);
    }

    #[test]
    fn keys_typed_ahead_are_delivered_in_order_as_the_strobe_is_cleared() {
        let mut adb = Adb::default();
        for k in *b"abc" {
            adb.key_down(k);
        }
        assert_eq!(adb.read_key(), 0xE1, "the first key waits at the register");
        adb.clear_strobe();
        assert_eq!(adb.read_key(), 0xE2);
        adb.clear_strobe();
        assert_eq!(adb.read_key(), 0xE3);
        adb.clear_strobe();
        assert_eq!(adb.read_key(), 0x63, "nothing left: strobe clear");
        // The queue is bounded, so a stuck key cannot grow it without limit.
        for _ in 0..100 {
            adb.key_down(b'x');
        }
        assert!(adb.typed_ahead.len() <= 32);
    }

    /// Send `cmd` and its parameters, wait out the delay, and read the one-byte answer.
    fn ask(adb: &mut Adb, bytes: &[u8]) -> u8 {
        for &b in bytes {
            adb.write_data(b);
        }
        adb.set_time(adb.now + 100_000);
        adb.read_data()
    }

    #[test]
    fn the_micro_version_is_the_answer_to_command_0d() {
        assert_eq!(ask(&mut Adb::default(), &[0x0D]), 6);
    }

    #[test]
    fn micro_memory_reads_give_zero_in_ram_and_a_checksummed_stand_in_rom() {
        let mut adb = Adb::default();
        assert_eq!(ask(&mut adb, &[0x09, 0x51, 0x00]), 0, "RAM");
        // The ROM's self-test adds the 16-bit words from $1000 and wants $2672.
        let mut sum = 0u32;
        for word in 0..2048u16 {
            let lo = ask(
                &mut adb,
                &[0x09, (word * 2) as u8, 0x10 + (word >> 7) as u8],
            );
            let hi = ask(
                &mut adb,
                &[0x09, (word * 2 + 1) as u8, 0x10 + (word >> 7) as u8],
            );
            sum += u32::from(lo) | u32::from(hi) << 8;
        }
        assert_eq!(sum & 0xFFFF, 0x2672);
    }

    #[test]
    fn a_supplied_micro_rom_is_served_at_its_addresses() {
        let mut adb = Adb::default();
        assert!(!adb.load_micro_rom(&[0; 100]), "wrong size");
        let mut rom = vec![0u8; 4096];
        rom[0x234] = 0x5A;
        assert!(adb.load_micro_rom(&rom));
        assert_eq!(ask(&mut adb, &[0x09, 0x34, 0x12]), 0x5A);
        assert_eq!(
            ask(&mut adb, &[0x09, 0x34, 0x32]),
            0x5A,
            "addresses wrap at 8K"
        );
        let mut short = vec![0u8; 3072];
        short[0] = 0x77;
        assert!(adb.load_micro_rom(&short));
        assert_eq!(
            ask(&mut adb, &[0x09, 0x00, 0x14]),
            0x77,
            "3072 bytes start at $1400"
        );
        assert_eq!(ask(&mut adb, &[0x09, 0x00, 0x10]), 0, "below it reads 0");
    }

    #[test]
    fn a_key_code_already_at_128_or_more_keeps_its_strobe_bit() {
        let mut adb = Adb::default();
        adb.key_down(0xC1);
        adb.key_down(0xC2);
        assert_eq!(adb.read_key(), 0xC1);
        adb.clear_strobe();
        assert_eq!(adb.read_key(), 0xC2, "the one typed ahead");
    }

    #[test]
    fn the_key_full_flag_follows_the_strobe() {
        let mut adb = Adb::default();
        assert_eq!(adb.read_status() & status::KEY_FULL, 0, "nothing typed");
        adb.key_down(b'A');
        assert_ne!(adb.read_status() & status::KEY_FULL, 0);
        adb.clear_strobe();
        assert_eq!(adb.read_key(), 0x41, "the code stays, the strobe is clear");
        assert_eq!(adb.read_status() & status::KEY_FULL, 0);
    }

    #[test]
    fn only_the_three_enable_bits_of_the_status_register_can_be_written() {
        let mut adb = Adb::default();
        adb.write_status(0xFF);
        assert_eq!(adb.read_status(), 0x54);
        adb.write_status(0x00);
        assert_eq!(adb.read_status(), 0);
        for bit in [
            status::MOUSE_IRQ_EN,
            status::DATA_IRQ_EN,
            status::KEY_IRQ_EN,
        ] {
            adb.write_status(bit);
            assert_eq!(adb.read_status(), bit);
        }
    }

    /// Every combination of pending sources and enables: it interrupts when an enabled source is pending.
    #[test]
    fn the_interrupt_line_is_any_pending_source_that_is_enabled() {
        for pending in 0..8u8 {
            for enables in 0..8u8 {
                let mut adb = Adb::default();
                let mut want = false;
                if pending & 1 != 0 {
                    adb.mouse_move(1, 1);
                    want |= enables & 1 != 0;
                }
                if pending & 2 != 0 {
                    adb.write_data(0x0B);
                    adb.set_time(FIRST_BYTE_DELAY);
                    want |= enables & 2 != 0;
                }
                if pending & 4 != 0 {
                    adb.key_down(b'A');
                    want |= enables & 4 != 0;
                }
                adb.write_status(
                    if enables & 1 != 0 {
                        status::MOUSE_IRQ_EN
                    } else {
                        0
                    } | if enables & 2 != 0 {
                        status::DATA_IRQ_EN
                    } else {
                        0
                    } | if enables & 4 != 0 {
                        status::KEY_IRQ_EN
                    } else {
                        0
                    },
                );
                assert_eq!(
                    adb.irq(),
                    want,
                    "pending {pending:03b} enables {enables:03b}"
                );
            }
        }
    }
}
