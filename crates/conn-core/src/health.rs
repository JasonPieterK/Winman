//! What a drive says about its own wear: the NVMe log page, or the SMART table
//! of a SATA drive (also behind a USB bridge that passes it on).

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Health {
    /// The drive's own estimate of its life used, percent. It can pass 100.
    pub used: Option<u8>,
    /// Spare blocks left, percent.
    pub spare: Option<u8>,
    /// The drive itself says something is wrong.
    pub warning: bool,
    pub written_bytes: u64,
    pub read_bytes: u64,
    pub power_on_hours: u64,
    pub power_cycles: u64,
    pub unsafe_shutdowns: u64,
    pub media_errors: u64,
}

/// The chip in a USB box that holds an NVMe drive. Each takes its own command.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bridge {
    Asmedia,
    Jmicron,
    Realtek,
}

/// Which chip a USB device is. Only boxes known to take the command are listed
/// (USB ids as smartmontools' drive list gives them): the commands are the
/// maker's own, and must not reach other devices.
pub fn bridge(vendor: u16, product: u16) -> Option<Bridge> {
    match (vendor, product) {
        (0x152d, 0x0583 | 0xa583) => Some(Bridge::Jmicron),
        (0x174c, 0x2362..=0x2364)
        | (0x0411, 0x039d)
        | (0x04e8, 0x4001 | 0x61fb | 0x61fd)
        | (0x0781, 0x55ae | 0x55af | 0x55bb)
        | (0x0b05, 0x1932)
        | (0x0bc2, 0xaa1a)
        | (0x1058, 0x266e)
        | (0x14b0, 0x020b)
        | (0x1e91, 0xde79) => Some(Bridge::Asmedia),
        (0x0bda | 0x0dd8, 0x9210) | (0x0bda, 0x9220) | (0x1de1, 0xe101) => Some(Bridge::Realtek),
        _ => None,
    }
}

/// The vendor and product in a device id such as `USB\VID_152D&PID_0583\…`.
pub fn usb_ids(id: &str) -> Option<(u16, u16)> {
    let id = id.to_ascii_uppercase();
    let rest = id.strip_prefix("USB\\VID_")?;
    let vendor = u16::from_str_radix(rest.get(..4)?, 16).ok()?;
    let product = rest.get(4..)?.strip_prefix("&PID_")?;
    Some((vendor, u16::from_str_radix(product.get(..4)?, 16).ok()?))
}

/// Read the NVMe "SMART / health information" log page.
pub fn parse(log: &[u8]) -> Option<Health> {
    if log.len() < 176 {
        return None;
    }
    // The counters are 128 bits; no drive gets near the top half.
    let count = |at: usize| {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(&log[at..at + 8]);
        u64::from_le_bytes(bytes)
    };
    // A data unit is a thousand blocks of 512 bytes.
    let bytes = |at: usize| count(at).saturating_mul(512_000);
    let health = Health {
        warning: log[0] != 0,
        spare: Some(log[3]),
        used: Some(log[5]),
        read_bytes: bytes(32),
        written_bytes: bytes(48),
        power_cycles: count(112),
        power_on_hours: count(128),
        unsafe_shutdowns: count(144),
        media_errors: count(160),
    };
    // An empty page means the drive did not answer.
    (log[..176].iter().any(|b| *b != 0)).then_some(health)
}

/// Read a SATA drive's 512 byte SMART data and, if it gave them, the
/// thresholds that go with it.
pub fn parse_ata(data: &[u8], thresholds: &[u8]) -> Option<Health> {
    if data.len() < 362 {
        return None;
    }
    // Thirty slots of twelve bytes: number, two flag bytes, the value scored
    // 0 to 100 or more, the worst score, and six bytes of raw count.
    let rows = || {
        data[2..362]
            .as_chunks::<12>()
            .0
            .iter()
            .filter(|row| row[0] != 0)
    };
    let find = |number: u8| rows().find(|row| row[0] == number);
    let raw = |number: u8| {
        find(number).map(|row| {
            let mut bytes = [0; 8];
            bytes[..6].copy_from_slice(&row[5..11]);
            u64::from_le_bytes(bytes)
        })
    };
    rows().next()?;
    let failing = rows().any(|row| {
        let limit = thresholds
            .get(2..362)
            .and_then(|t| t.as_chunks::<12>().0.iter().find(|t| t[0] == row[0]))
            .map_or(0, |t| t[1]);
        // Bit 0 marks the scores that predict failure.
        row[1] & 1 == 1 && limit != 0 && row[3] <= limit
    });
    // Makers number their wear score differently. Each counts down from 100.
    let life_left = [231, 233, 177, 202, 169]
        .into_iter()
        .find_map(|n| find(n).map(|row| row[3]))
        .filter(|v| *v <= 100);
    let blocks = |number: u8| raw(number).unwrap_or(0).saturating_mul(512);
    Some(Health {
        used: life_left.map(|left| 100 - left),
        spare: find(232).map(|row| row[3].min(100)),
        warning: failing,
        written_bytes: blocks(241),
        read_bytes: blocks(242),
        // Some drives keep minutes or milliseconds in the upper bytes.
        power_on_hours: raw(9).unwrap_or(0) & 0xffff_ffff,
        power_cycles: raw(12).unwrap_or(0),
        unsafe_shutdowns: raw(192).or_else(|| raw(174)).unwrap_or(0),
        // Sectors moved aside, waiting to be, or lost for good.
        media_errors: [5, 197, 198]
            .into_iter()
            .filter_map(raw)
            .map(|v| v & 0xffff_ffff)
            .sum(),
    })
}

/// The log pages a SAS drive is asked for.
pub const SAS_PAGES: [u8; 6] = [0x2F, 0x02, 0x03, 0x0E, 0x11, 0x15];

/// One parameter of a SCSI log page: its number and its bytes.
fn parameters(page: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    let length = page
        .get(2..4)
        .map_or(0, |l| usize::from(u16::from_be_bytes([l[0], l[1]])));
    let mut rest = page.get(4..(4 + length).min(page.len())).unwrap_or(&[]);
    std::iter::from_fn(move || {
        let [a, b, _, size, after @ ..] = rest else {
            return None;
        };
        let size = usize::from(*size);
        let value = after.get(..size)?;
        rest = &after[size..];
        Some((u16::from_be_bytes([*a, *b]), value))
    })
}

fn big_endian(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0u64, |total, b| total.wrapping_shl(8) | u64::from(*b))
}

/// Health from a SAS drive's log pages, as `SAS_PAGES` asks for them. The
/// first byte of each says which page it is.
pub fn parse_sas(pages: &[Vec<u8>]) -> Option<Health> {
    let page = |number: u8| {
        pages
            .iter()
            .find(|p| p.first().is_some_and(|b| b & 0x3F == number))
    };
    let value = |number: u8, wanted: u16| {
        page(number).and_then(|p| parameters(p).find(|(n, _)| *n == wanted).map(|(_, v)| v))
    };
    // Without the drive's own verdict there is nothing to trust.
    let verdict = value(0x2F, 0)?;
    let count = |number: u8, wanted: u16| value(number, wanted).map_or(0, big_endian);
    Some(Health {
        warning: verdict.first().is_some_and(|asc| *asc != 0),
        used: value(0x11, 1).and_then(|v| v.get(3).copied()),
        spare: None,
        written_bytes: count(0x02, 5),
        read_bytes: count(0x03, 5),
        media_errors: count(0x02, 6).saturating_add(count(0x03, 6)),
        power_on_hours: value(0x15, 0).map_or(0, |v| big_endian(&v[..v.len().min(4)]) / 60),
        power_cycles: count(0x0E, 4),
        unsafe_shutdowns: 0,
    })
}

/// The one line form used between Conn and its background service.
pub fn to_line(h: &Health) -> String {
    let maybe = |v: Option<u8>| v.map_or_else(|| "-".to_owned(), |v| v.to_string());
    format!(
        "{} {} {} {} {} {} {} {} {}",
        maybe(h.used),
        maybe(h.spare),
        u8::from(h.warning),
        h.written_bytes,
        h.read_bytes,
        h.power_on_hours,
        h.power_cycles,
        h.unsafe_shutdowns,
        h.media_errors
    )
}

pub fn from_line(line: &str) -> Option<Health> {
    let f: Vec<&str> = line.split(' ').collect();
    let [used, spare, warning, rest @ ..] = f.as_slice() else {
        return None;
    };
    let n: Vec<u64> = rest.iter().map(|v| v.parse().ok()).collect::<Option<_>>()?;
    let [
        written_bytes,
        read_bytes,
        power_on_hours,
        power_cycles,
        unsafe_shutdowns,
        media_errors,
    ] = n[..]
    else {
        return None;
    };
    Some(Health {
        used: used.parse().ok(),
        spare: spare.parse().ok(),
        warning: *warning == "1",
        written_bytes,
        read_bytes,
        power_on_hours,
        power_cycles,
        unsafe_shutdowns,
        media_errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_usb_boxes_get_their_command() {
        let ids = usb_ids(r"usb\vid_152d&pid_0583\0123456789").unwrap();
        assert_eq!(bridge(ids.0, ids.1), Some(Bridge::Jmicron));
        assert_eq!(bridge(0x174c, 0x2362), Some(Bridge::Asmedia));
        assert_eq!(bridge(0x0bda, 0x9210), Some(Bridge::Realtek));
        // A SATA box from the same maker is left alone.
        assert_eq!(bridge(0x174c, 0x55aa), None);
        assert_eq!(usb_ids(r"SCSI\Disk&Ven_NVMe"), None);
    }

    #[test]
    fn a_line_comes_back() {
        let health = Health {
            used: Some(7),
            warning: true,
            written_bytes: 5,
            media_errors: 2,
            ..Health::default()
        };
        assert_eq!(from_line(&to_line(&health)), Some(health));
        assert_eq!(from_line("none"), None);
    }

    #[test]
    fn reads_the_log_page() {
        let mut log = [0u8; 512];
        log[3] = 100;
        log[5] = 7;
        log[48] = 2;
        log[128] = 40;
        log[144] = 3;
        let health = parse(&log).unwrap();
        assert_eq!(
            (health.spare, health.used, health.warning),
            (Some(100), Some(7), false)
        );
        assert_eq!(health.written_bytes, 1_024_000);
        assert_eq!((health.power_on_hours, health.unsafe_shutdowns), (40, 3));
        assert!(parse(&[0; 512]).is_none());
        assert!(parse(&[1; 10]).is_none());
    }

    #[test]
    fn reads_sas_log_pages() {
        let page = |number: u8, params: &[(u16, &[u8])]| {
            let mut body = Vec::new();
            for (code, value) in params {
                body.extend_from_slice(&code.to_be_bytes());
                body.push(0);
                body.push(value.len() as u8);
                body.extend_from_slice(value);
            }
            let mut page = vec![number, 0];
            page.extend_from_slice(&(body.len() as u16).to_be_bytes());
            page.extend(body);
            page
        };
        let pages = [
            page(0x2F, &[(0, &[0, 0, 31])]),
            page(0x02, &[(5, &[0, 0, 4, 0]), (6, &[2])]),
            page(0x03, &[(6, &[1])]),
            page(0x11, &[(1, &[0, 0, 0, 12])]),
            page(0x15, &[(0, &[0, 0, 0x1C, 0x20, 0, 0, 0, 0])]),
        ];
        let health = parse_sas(&pages).unwrap();
        assert_eq!((health.used, health.warning), (Some(12), false));
        assert_eq!((health.written_bytes, health.media_errors), (1024, 3));
        assert_eq!(health.power_on_hours, 120);
        assert!(parse_sas(&pages[1..]).is_none());
        assert!(parse_sas(&[vec![0x2F, 0, 0xFF, 0xFF, 0]]).is_none());
    }

    #[test]
    fn reads_a_sata_table() {
        let mut data = [0u8; 512];
        let mut limits = [0u8; 512];
        let mut row = |slot: usize, number: u8, score: u8, raw: u64| {
            let at = 2 + slot * 12;
            data[at] = number;
            data[at + 1] = 1;
            data[at + 3] = score;
            data[at + 5..at + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
        };
        row(0, 5, 100, 3);
        row(1, 9, 98, 1200);
        row(2, 231, 93, 0);
        row(3, 241, 100, 2000);
        let health = parse_ata(&data, &limits).unwrap();
        assert_eq!((health.used, health.spare), (Some(7), None));
        assert_eq!((health.power_on_hours, health.media_errors), (1200, 3));
        assert_eq!(health.written_bytes, 1_024_000);
        assert!(!health.warning);
        limits[2] = 5;
        limits[3] = 100;
        assert!(parse_ata(&data, &limits).unwrap().warning);
        assert!(parse_ata(&[0; 512], &limits).is_none());
    }
}
