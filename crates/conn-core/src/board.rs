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

/// The timings one memory channel runs. A value of 0 means this processor's
/// controller does not give it in a place Conn knows.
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

/// Memory types, as the firmware's tables number them.
pub const DDR4: u8 = 26;
pub const DDR5: u8 = 34;
pub const LPDDR5: u8 = 35;

/// Bits of a register, counted from the lowest.
fn bits(value: u32, at: u32, wide: u32) -> u32 {
    (value >> at) & ((1 << wide) - 1)
}

/// The data rate of AMD DDR5 and LPDDR5, checked against the firmware's: the
/// register holds it, or half of it.
fn zen5_speed(config: u32, firmware_speed: u32) -> Option<u32> {
    let held = config & 0xFFFF;
    let wide = held << (bits(config, 26, 2) + 1);
    [held, held * 2, wide]
        .into_iter()
        .find(|&rate| close(rate, firmware_speed))
}

/// Whether two data rates are the same memory, within 4 in 100.
fn close(rate: u32, firmware_speed: u32) -> bool {
    firmware_speed > 0 && rate.abs_diff(firmware_speed) * 25 <= firmware_speed
}

/// The same for DDR5 on AMD (Zen 3+ and newer). Only the main timings sit in
/// known places, so the others are left at 0.
pub fn zen_ddr5(
    channel: u32,
    firmware_speed: u32,
    mut read: impl FnMut(u32) -> Option<u32>,
) -> Option<Timings> {
    let base = channel << 20;
    let mut register = |at: u32| read(base + 0x50000 + at).filter(|&v| v != u32::MAX);
    // A channel with no chip select switched on holds no memory.
    if !(0..4).any(|n| register(4 * n).is_some_and(|v| v & 1 == 1)) {
        return None;
    }
    let speed = zen5_speed(register(0x200)?, firmware_speed)?;
    let first = register(0x204)?;
    let second = register(0x208)?;
    Some(Timings {
        speed,
        cl: bits(first, 0, 6),
        ras: bits(first, 8, 7),
        rcd_read: bits(first, 16, 6),
        rcd_write: bits(first, 24, 6),
        rc: bits(second, 0, 8),
        rp: bits(second, 16, 6),
        ..Timings::default()
    })
}

/// How the memory controller of an Intel processor lays out its registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Imc {
    Haswell,
    Skylake,
    IceLake,
    TigerLake,
    AlderLake,
    MeteorLake,
}

/// The layout for a family 6 processor model, where Conn knows it.
pub fn imc(model: u32) -> Option<Imc> {
    Some(match model {
        0x3C | 0x3D | 0x45 | 0x46 | 0x47 => Imc::Haswell,
        0x4E | 0x5E | 0x8E | 0x9E | 0xA5 | 0xA6 => Imc::Skylake,
        0x7D | 0x7E | 0xA7 => Imc::IceLake,
        0x8C | 0x8D => Imc::TigerLake,
        0x97 | 0x9A | 0xB7 | 0xBA | 0xBF => Imc::AlderLake,
        0xAA | 0xAC | 0xB5 | 0xBD | 0xC5 | 0xC6 => Imc::MeteorLake,
        _ => return None,
    })
}

/// One channel's main timings from an Intel controller. `read` gives the
/// register at an offset in the controller's memory window (MCHBAR). The data
/// rate is not there in a form Conn trusts, so it is the firmware's.
pub fn intel(
    layout: Imc,
    channel: u32,
    firmware_speed: u32,
    mut read: impl FnMut(u32) -> Option<u32>,
) -> Option<Timings> {
    if channel > 1 {
        return None;
    }
    let mut register = |at: u32| read(at).filter(|&v| v != u32::MAX);
    let mut t = Timings {
        speed: firmware_speed,
        ..Timings::default()
    };
    match layout {
        Imc::Haswell => {
            if register(0x5004 + 4 * channel)? & 0xFFFF == 0 {
                return None;
            }
            let first = register(0x4000 + 0x400 * channel)?;
            t.cl = bits(register(0x4014 + 0x400 * channel)?, 0, 5);
            t.rcd_read = bits(first, 0, 5);
            t.rp = bits(first, 5, 5);
            t.ras = bits(first, 10, 6);
        }
        Imc::Skylake | Imc::IceLake => {
            if register(0x500C + 4 * channel)? & 0x003F_003F == 0 {
                return None;
            }
            let first = register(0x4000 + 0x400 * channel)?;
            let cas = register(0x4070 + 0x400 * channel)?;
            t.rcd_read = bits(first, 0, 6);
            t.rp = t.rcd_read;
            if layout == Imc::Skylake {
                t.cl = bits(cas, 16, 5);
                t.ras = bits(first, 8, 7);
            } else {
                t.cl = bits(cas, 16, 6);
                t.ras = bits(first, 9, 7);
            }
        }
        // From here each channel has its own controller, with two halves.
        Imc::TigerLake => {
            let base = channel * 0x10000;
            let half = (0..2).find(|half| {
                register(base + 0x500C + 4 * half).is_some_and(|v| v & 0x007F_007F != 0)
            })?;
            let at = base + 0x400 * half;
            let first = register(at + 0x4000)?;
            let next = register(at + 0x4004)?;
            let cas = register(at + 0x4070)?;
            t.rp = bits(first, 0, 7);
            t.ras = bits(next, 1, 8);
            t.rcd_read = bits(next, 9, 7);
            t.cl = bits(cas, 16, 7);
            t.cwl = bits(cas, 23, 7);
        }
        Imc::AlderLake | Imc::MeteorLake => {
            let base = channel * 0x10000;
            let half = (0..2).find(|half| {
                register(base + 0xD80C + 4 * half).is_some_and(|v| v & 0x007F_007F != 0)
            })?;
            let at = base + 0x800 * half;
            let first = register(at + 0xE000)?;
            let next = register(at + 0xE004)?;
            t.rp = bits(first, 0, 8);
            t.cl = bits(register(at + 0xE070)?, 16, 7);
            if layout == Imc::AlderLake {
                t.ras = bits(next, 10, 9);
                t.rcd_read = bits(next, 19, 8);
            } else {
                t.ras = bits(next, 13, 9);
                t.rcd_read = bits(register(at + 0xE138)?, 22, 8);
            }
        }
    }
    Some(t)
}

/// Degrees from a DDR4 module's own sensor (JEDEC JC-42.4), register 5. The
/// word arrives with its bytes swapped.
pub fn ddr4_temperature(word: u16) -> Option<f32> {
    let raw = i32::from(word.swap_bytes() & 0x1FFF);
    let signed = if raw & 0x1000 != 0 { raw - 0x2000 } else { raw };
    plausible_degrees(signed as f32 * 0.0625)
}

/// Degrees from a DDR5 module's hub (JEDEC SPD5118), registers 49 and 50.
pub fn ddr5_temperature(word: u16) -> Option<f32> {
    let raw = i32::from((word >> 2) & 0x7FF);
    let signed = if raw & 0x400 != 0 { raw - 0x800 } else { raw };
    plausible_degrees(signed as f32 * 0.25)
}

fn plausible_degrees(degrees: f32) -> Option<f32> {
    (degrees > 0.0 && degrees < 125.0).then_some(degrees)
}

/// Whether the numbers can be real, and the speed is the one the firmware
/// says the memory runs at. If not, the registers were not what was expected.
pub fn believable(t: &Timings, firmware_speed: u32) -> bool {
    close(t.speed, firmware_speed)
        && (5..=90).contains(&t.cl)
        && (5..=130).contains(&t.rcd_read)
        && (5..=130).contains(&t.rp)
        && (15..=250).contains(&t.ras)
        && t.ras > t.rcd_read
        && (t.rc == 0 || t.rc >= t.ras)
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
        assert!(!believable(&Timings { cl: 100, ..t }, 3200));
        assert!(zen_ddr4(0, |_| Some(0)).is_none());
        assert!(zen_ddr4(0, |_| None).is_none());
    }

    fn table(pairs: &[(u32, u32)]) -> impl FnMut(u32) -> Option<u32> + '_ {
        |at| Some(pairs.iter().find(|p| p.0 == at).map_or(0, |p| p.1))
    }

    #[test]
    fn intel_controllers_are_read_by_layout() {
        assert_eq!(imc(0x9E), Some(Imc::Skylake));
        assert_eq!(imc(0x97), Some(Imc::AlderLake));
        assert_eq!(imc(0x2A), None);
        let main = |t: Timings| (t.cl, t.rcd_read, t.rp, t.ras);

        let haswell = [
            (0x5004, 0x0808),
            (0x4000, 11 | (11 << 5) | (28 << 10)),
            (0x4014, 11),
        ];
        let t = intel(Imc::Haswell, 0, 1600, table(&haswell)).unwrap();
        assert_eq!(main(t), (11, 11, 11, 28));
        assert!(believable(&t, 1600));
        assert!(intel(Imc::Haswell, 1, 1600, table(&haswell)).is_none());

        let skylake = [(0x5010, 8), (0x4400, 18 | (36 << 8)), (0x4470, 16 << 16)];
        let t = intel(Imc::Skylake, 1, 3200, table(&skylake)).unwrap();
        assert_eq!(main(t), (16, 18, 18, 36));

        let ice = [(0x500C, 8), (0x4000, 22 | (52 << 9)), (0x4070, 22 << 16)];
        let t = intel(Imc::IceLake, 0, 3200, table(&ice)).unwrap();
        assert_eq!(main(t), (22, 22, 22, 52));

        let tiger = [
            (0x1500C, 16),
            (0x14000, 22),
            (0x14004, (52 << 1) | (22 << 9)),
            (0x14070, (22 << 16) | (20 << 23)),
        ];
        let t = intel(Imc::TigerLake, 1, 3200, table(&tiger)).unwrap();
        assert_eq!(main(t), (22, 22, 22, 52));
        assert_eq!(t.cwl, 20);

        // The second half of the second controller holds the memory.
        let alder = [
            (0x1D810, 32),
            (0x1E800, 38),
            (0x1E804, (76 << 10) | (38 << 19)),
            (0x1E870, 36 << 16),
        ];
        let t = intel(Imc::AlderLake, 1, 4800, table(&alder)).unwrap();
        assert_eq!(main(t), (36, 38, 38, 76));
        assert!(believable(&t, 4800));

        let meteor = [
            (0xD80C, 32),
            (0xE000, 39),
            (0xE004, 90 << 13),
            (0xE070, 40 << 16),
            (0xE138, 39 << 22),
        ];
        let t = intel(Imc::MeteorLake, 0, 5600, table(&meteor)).unwrap();
        assert_eq!(main(t), (40, 39, 39, 90));

        // All ones is a register that is not there.
        assert!(intel(Imc::Skylake, 0, 3200, |_| Some(u32::MAX)).is_none());
        assert!(intel(Imc::AlderLake, 0, 3200, |_| Some(0)).is_none());
    }

    #[test]
    fn amd_ddr5_is_checked_against_the_firmware_speed() {
        let registers = [
            (0x50000, 1),
            (0x50200, 3000),
            (0x50204, 30 | (76 << 8) | (38 << 16) | (38 << 24)),
            (0x50208, 114 | (38 << 16)),
        ];
        let t = zen_ddr5(0, 6000, table(&registers)).unwrap();
        assert_eq!(
            (t.speed, t.cl, t.rcd_read, t.rp, t.ras, t.rc),
            (6000, 30, 38, 38, 76, 114)
        );
        assert!(believable(&t, 6000));
        assert!(zen_ddr5(0, 4800, table(&registers)).is_none());
        assert!(zen_ddr5(1, 6000, table(&registers)).is_none());
    }

    #[test]
    fn memory_temperatures_are_decoded() {
        // 42.5 degrees: 680 sixteenths, high byte first on the wire.
        assert_eq!(ddr4_temperature(680u16.swap_bytes()), Some(42.5));
        // 45.25 degrees: 181 quarters in bits 2 to 12.
        assert_eq!(ddr5_temperature(181 << 2), Some(45.25));
        assert_eq!(ddr4_temperature(0), None);
        assert_eq!(ddr5_temperature(0xFFFF), None);
    }
}
