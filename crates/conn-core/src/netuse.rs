//! Which program moved how much over the network, read out of Windows' own
//! network trace.

use std::collections::HashMap;

/// Bytes since the trace began.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    pub sent: u64,
    pub received: u64,
    /// Both ways, between programs on this PC.
    pub loopback: u64,
}

impl Traffic {
    pub fn since(self, before: Self) -> Self {
        Self {
            sent: self.sent.saturating_sub(before.sent),
            received: self.received.saturating_sub(before.received),
            loopback: self.loopback.saturating_sub(before.loopback),
        }
    }

    pub fn add(&mut self, other: Self) {
        self.sent += other.sent;
        self.received += other.received;
        self.loopback += other.loopback;
    }
}

/// One record of the `Microsoft-Windows-Kernel-Network` trace: the program,
/// and what it moved. Each starts with the program's id, the byte count and
/// the two addresses.
pub fn parse(event: u16, data: &[u8]) -> Option<(u32, Traffic)> {
    // TCP and UDP, over both kinds of address: send and receive.
    let (sending, six) = match event {
        10 | 42 => (true, false),
        11 | 43 => (false, false),
        26 | 58 => (true, true),
        27 | 59 => (false, true),
        _ => return None,
    };
    let number = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let pid = number(0)?;
    let size = u64::from(number(4)?);
    let local = if six {
        data.get(8..24)
            .is_some_and(|a| a[..15].iter().all(|b| *b == 0) && a[15] == 1)
    } else {
        data.get(8) == Some(&127)
    };
    let mut traffic = Traffic::default();
    if local {
        traffic.loopback = size;
    } else if sending {
        traffic.sent = size;
    } else {
        traffic.received = size;
    }
    Some((pid, traffic))
}

/// The line form used between Conn and its background service.
pub fn to_lines(totals: &HashMap<u32, Traffic>) -> String {
    let mut out = String::new();
    for (pid, t) in totals {
        out += &format!("{pid} {} {} {}\n", t.sent, t.received, t.loopback);
    }
    out
}

pub fn line(text: &str) -> Option<(u32, Traffic)> {
    let mut parts = text.split(' ').map(str::trim);
    let pid = parts.next()?.parse().ok()?;
    let mut number = || parts.next()?.parse().ok();
    Some((
        pid,
        Traffic {
            sent: number()?,
            received: number()?,
            loopback: number()?,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_trace_records() {
        let mut data = vec![0u8; 28];
        data[..4].copy_from_slice(&42u32.to_le_bytes());
        data[4..8].copy_from_slice(&1500u32.to_le_bytes());
        data[8] = 93;
        assert_eq!(parse(10, &data).unwrap().1.sent, 1500);
        assert_eq!(
            parse(43, &data).unwrap(),
            (
                42,
                Traffic {
                    received: 1500,
                    ..Traffic::default()
                }
            )
        );
        data[8] = 127;
        assert_eq!(parse(11, &data).unwrap().1.loopback, 1500);
        assert!(parse(12, &data).is_none());
        assert!(parse(10, &data[..6]).is_none());
    }

    #[test]
    fn lines_come_back() {
        let mut totals = HashMap::new();
        let traffic = Traffic {
            sent: 1,
            received: 2,
            loopback: 3,
        };
        totals.insert(7, traffic);
        assert_eq!(line(to_lines(&totals).trim_end()), Some((7, traffic)));
        assert!(line("7 1 2").is_none());
    }
}
