//! The memory slots, from the table the PC's firmware keeps (SMBIOS type 17).

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Slot {
    /// What the board calls the slot.
    pub name: String,
    /// Bytes, 0 when the slot is empty.
    pub size: u64,
    /// Millions of transfers a second, 0 when not said.
    pub speed: u32,
    /// SMBIOS memory type: 26 is DDR4, 34 is DDR5.
    pub kind: u8,
    pub maker: String,
    pub part: String,
}

/// The text numbered `number` among a structure's strings.
fn string(strings: &[&[u8]], number: u8) -> String {
    usize::from(number)
        .checked_sub(1)
        .and_then(|i| strings.get(i))
        .map_or_else(String::new, |s| {
            String::from_utf8_lossy(s).trim().to_owned()
        })
}

/// One structure of the table: its type, its fixed part and its strings.
struct Structure<'a> {
    kind: u8,
    body: &'a [u8],
    strings: Vec<&'a [u8]>,
}

/// Each structure of a raw SMBIOS table.
fn structures(table: &[u8]) -> Vec<Structure<'_>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + 4 <= table.len() {
        let (kind, length) = (table[at], usize::from(table[at + 1]));
        if length < 4 || at + length > table.len() {
            break;
        }
        // The strings follow, ended by two zero bytes.
        let mut end = at + length;
        while end + 1 < table.len() && !(table[end] == 0 && table[end + 1] == 0) {
            end += 1;
        }
        let strings = table[at + length..end]
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .collect();
        let body = &table[at..at + length];
        found.push(Structure {
            kind,
            body,
            strings,
        });
        if kind == 127 {
            break;
        }
        at = end + 2;
    }
    found
}

/// The motherboard's maker and name, and the firmware's version.
pub fn board(table: &[u8]) -> (String, String) {
    let (mut board, mut firmware) = (String::new(), String::new());
    for Structure {
        kind,
        body,
        strings,
    } in structures(table)
    {
        let named = |at: usize| string(&strings, body.get(at).copied().unwrap_or(0));
        match kind {
            0 => firmware = named(0x05),
            2 => board = format!("{} {}", named(0x04), named(0x05)).trim().to_owned(),
            _ => {}
        }
    }
    (board, firmware)
}

/// The slots in a raw SMBIOS table, without the 8 byte header Windows adds.
pub fn memory_slots(table: &[u8]) -> Vec<Slot> {
    let mut slots = Vec::new();
    for Structure {
        kind,
        body,
        strings,
    } in structures(table)
    {
        let byte = |i: usize| body.get(i).copied().unwrap_or(0);
        let word = |i: usize| u16::from_le_bytes([byte(i), byte(i + 1)]);
        let long = |i: usize| u32::from(word(i)) | (u32::from(word(i + 2)) << 16);
        if kind == 17 {
            let mib = match word(0x0c) {
                0 | 0xffff => 0,
                0x7fff => u64::from(long(0x1c) & 0x7fff_ffff),
                size if size & 0x8000 != 0 => u64::from(size & 0x7fff) / 1024,
                size => u64::from(size),
            };
            // The speed it runs at, else the speed it can do.
            let speed = match word(0x20) {
                0 | 0xffff => word(0x15),
                configured => configured,
            };
            slots.push(Slot {
                name: string(&strings, byte(0x10)),
                size: mib * 1024 * 1024,
                speed: if mib == 0 || speed == 0xffff {
                    0
                } else {
                    u32::from(speed)
                },
                kind: byte(0x12),
                maker: string(&strings, byte(0x17)),
                part: string(&strings, byte(0x1a)),
            });
        }
    }
    slots
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(size: u16, speed: u16, strings: &[&str]) -> Vec<u8> {
        let mut body = vec![0u8; 0x28];
        body[0] = 17;
        body[1] = 0x28;
        body[0x0c..0x0e].copy_from_slice(&size.to_le_bytes());
        body[0x10] = 1;
        body[0x15..0x17].copy_from_slice(&speed.to_le_bytes());
        body[0x17] = 2;
        body[0x1a] = 3;
        for s in strings {
            body.extend_from_slice(s.as_bytes());
            body.push(0);
        }
        body.push(0);
        body
    }

    #[test]
    fn slots_are_read_and_a_broken_table_ends_quietly() {
        let mut table = device(16384, 3200, &["DIMM_A2", "Kingston", "KF432C16 "]);
        table.extend(device(0, 0, &["DIMM_B2"]));
        table.extend([127, 4, 0, 0, 0, 0]);
        let slots = memory_slots(&table);
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].name, "DIMM_A2");
        assert_eq!(slots[0].size, 16 << 30);
        assert_eq!(slots[0].speed, 3200);
        assert_eq!(
            (slots[0].maker.as_str(), slots[0].part.as_str()),
            ("Kingston", "KF432C16")
        );
        assert_eq!(slots[1].size, 0);
        assert!(memory_slots(&[17, 200, 0, 0, 1]).is_empty());
        assert!(memory_slots(&[]).is_empty());
    }

    #[test]
    fn the_board_is_named() {
        let mut table = vec![0u8; 8];
        table[0] = 2;
        table[1] = 8;
        table[4] = 1;
        table[5] = 2;
        table.extend_from_slice(b"ASUSTeK\0PRIME B450M\0\0");
        assert_eq!(board(&table).0, "ASUSTeK PRIME B450M");
    }
}
