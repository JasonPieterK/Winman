//! What the motherboard's own chips say: fan speeds from the monitoring chip
//! and memory timings from the processor's memory controller. Only the
//! numbers are worked out here; `win::board` does the reading.

/// The monitoring chips whose fan registers are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    /// Nuvoton NCT6779D and its successors.
    Nuvoton(&'static str),
    /// ITE IT86xx and IT87xx.
    Ite,
}

/// Which chip an id from registers 0x20 and 0x21 names.
pub fn chip(id: u16) -> Option<Chip> {
    let nuvoton = match id & 0xFFF8 {
        0xC560 => Some("NCT6779D"),
        0xC800 => Some("NCT6791D"),
        0xC910 => Some("NCT6792D"),
        0xD120 => Some("NCT6793D"),
        0xD350 => Some("NCT6795D"),
        0xD420 => Some("NCT6796D"),
        0xD450 => Some("NCT6797D"),
        0xD428 => Some("NCT6798D"),
        0xD800 => Some("NCT6799D"),
        _ => None,
    };
    if let Some(name) = nuvoton {
        return Some(Chip::Nuvoton(name));
    }
    let ite = [
        0x8620, 0x8628, 0x8655, 0x8665, 0x8686, 0x8688, 0x8689, 0x8695, 0x8705, 0x8721, 0x8728,
        0x8771, 0x8772, 0x8790, 0x8792,
    ];
    ite.contains(&id).then_some(Chip::Ite)
}

/// Nuvoton's fan speed registers: bank in the high byte.
pub const NUVOTON_FANS: [u16; 7] = [0x4C0, 0x4C2, 0x4C4, 0x4C6, 0x4C8, 0x4CA, 0x4CE];
/// ITE's fan counter registers: low byte, high byte.
pub const ITE_FANS: [(u8, u8); 5] = [
    (0x0D, 0x18),
    (0x0E, 0x19),
    (0x0F, 0x1A),
    (0x80, 0x81),
    (0x82, 0x83),
];

/// Turns a minute from a Nuvoton register pair, `None` for a stopped or
/// missing fan.
pub fn nuvoton_rpm(high: u8, low: u8) -> Option<u32> {
    let rpm = u32::from(u16::from_be_bytes([high, low]));
    (rpm > 0 && rpm < 20_000).then_some(rpm)
}

/// ITE counts time between pulses, two pulses a turn.
pub fn ite_rpm(high: u8, low: u8) -> Option<u32> {
    let count = u32::from(u16::from_be_bytes([high, low]));
    if count == 0 || count == 0xFFFF {
        return None;
    }
    let rpm = 1_350_000 / (count * 2);
    (rpm > 0 && rpm < 20_000).then_some(rpm)
}

/// The timings a DDR4 controller of an AMD Ryzen processor runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timings {
    /// Millions of transfers a second.
    pub speed: u32,
    pub cl: u32,
    pub rcd_read: u32,
    pub rcd_write: u32,
    pub rp: u32,
    pub ras: u32,
    pub rc: u32,
    pub cwl: u32,
    pub rrd_short: u32,
    pub rrd_long: u32,
    pub faw: u32,
    pub wtr_short: u32,
    pub wtr_long: u32,
    pub wr: u32,
    pub rtp: u32,
    pub rfc: u32,
    pub refi: u32,
    /// Command rate: 1 or 2 clocks.
    pub command_rate: u32,
    pub gear_down: bool,
}

/// Read one channel's timings with `read`, which gives the controller's
/// register at an address. `None` when the channel has no memory or a register
/// could not be read.
pub fn zen_ddr4(channel: u32, mut read: impl FnMut(u32) -> Option<u32>) -> Option<Timings> {
    let base = channel << 20;
    let mut register = |at: u32| read(base + 0x50000 + at);
    let config = register(0x200)?;
    let bits = |value: u32, at: u32, wide: u32| (value >> at) & ((1 << wide) - 1);
    let ratio = bits(config, 0, 7);
    if ratio == 0 {
        return None;
    }
    let first = register(0x204)?;
    let second = register(0x208)?;
    let third = register(0x20C)?;
    let fourth = register(0x210)?;
    let fifth = register(0x214)?;
    let sixth = register(0x218)?;
    let refresh = register(0x230)?;
    let recover = register(0x260)?;
    Some(Timings {
        // The clock is the ratio times 33.33 MHz, and data moves twice a clock.
        speed: (ratio * 200 + 1) / 3,
        cl: bits(first, 0, 6),
        ras: bits(first, 8, 7),
        rcd_read: bits(first, 16, 6),
        rcd_write: bits(first, 24, 6),
        rc: bits(second, 0, 8),
        rp: bits(second, 16, 6),
        rrd_short: bits(third, 0, 5),
        rrd_long: bits(third, 8, 5),
        rtp: bits(third, 24, 5),
        faw: bits(fourth, 0, 8),
        cwl: bits(fifth, 0, 6),
        wtr_short: bits(fifth, 8, 5),
        wtr_long: bits(fifth, 16, 7),
        wr: bits(sixth, 0, 8),
        refi: bits(refresh, 0, 16),
        rfc: bits(recover, 0, 11),
        command_rate: 1 + bits(config, 10, 1),
        gear_down: bits(config, 11, 1) == 1,
    })
}

/// Whether the numbers can be real, and the speed is the one the firmware
/// says the memory runs at. If not, the registers were not what was expected.
pub fn believable(t: &Timings, firmware_speed: u32) -> bool {
    let close = firmware_speed > 0 && t.speed.abs_diff(firmware_speed) * 25 <= firmware_speed;
    close
        && (8..=40).contains(&t.cl)
        && (8..=40).contains(&t.rcd_read)
        && (8..=40).contains(&t.rp)
        && (20..=100).contains(&t.ras)
        && t.rc >= t.ras
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_are_known_by_id() {
        assert_eq!(chip(0xD428), Some(Chip::Nuvoton("NCT6798D")));
        assert_eq!(chip(0xD423), Some(Chip::Nuvoton("NCT6796D")));
        assert_eq!(chip(0x8688), Some(Chip::Ite));
        assert_eq!(chip(0xFFFF), None);
        assert_eq!(chip(0), None);
    }

    #[test]
    fn fan_registers_become_turns() {
        assert_eq!(nuvoton_rpm(0x04, 0xB0), Some(1200));
        assert_eq!(nuvoton_rpm(0, 0), None);
        assert_eq!(nuvoton_rpm(0xFF, 0xFF), None);
        assert_eq!(ite_rpm(0x02, 0x32), Some(1201));
        assert_eq!(ite_rpm(0xFF, 0xFF), None);
    }

    #[test]
    fn timings_are_taken_from_their_bits_and_checked() {
        // 3200 MT/s, 16-18-18-36.
        let registers = |at: u32| {
            Some(match at & 0xFFFFF {
                0x50200 => 48,
                0x50204 => 16 | (36 << 8) | (18 << 16) | (18 << 24),
                0x50208 => 74 | (18 << 16),
                0x5020C => 4 | (6 << 8) | (12 << 24),
                0x50210 => 34,
                0x50214 => 16 | (4 << 8) | (12 << 16),
                0x50218 => 24,
                0x50230 => 12480,
                0x50260 => 560,
                _ => 0,
            })
        };
        let t = zen_ddr4(1, registers).unwrap();
        assert_eq!(
            (t.speed, t.cl, t.rcd_read, t.rp, t.ras),
            (3200, 16, 18, 18, 36)
        );
        assert_eq!((t.command_rate, t.gear_down, t.rfc), (1, false, 560));
        assert!(believable(&t, 3200));
        assert!(!believable(&t, 2666));
        assert!(!believable(&Timings { cl: 63, ..t }, 3200));
        assert!(zen_ddr4(0, |_| Some(0)).is_none());
        assert!(zen_ddr4(0, |_| None).is_none());
    }
}
