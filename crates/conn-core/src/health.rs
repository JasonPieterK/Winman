//! What an NVMe drive says about its own wear.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Health {
    /// The drive's own estimate of its life used, percent. It can pass 100.
    pub used: u8,
    /// Spare blocks left, percent.
    pub spare: u8,
    /// The drive itself says something is wrong.
    pub warning: bool,
    pub written_bytes: u64,
    pub read_bytes: u64,
    pub power_on_hours: u64,
    pub power_cycles: u64,
    pub unsafe_shutdowns: u64,
    pub media_errors: u64,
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
        spare: log[3],
        used: log[5],
        read_bytes: bytes(32),
        written_bytes: bytes(48),
        power_cycles: count(112),
        power_on_hours: count(128),
        unsafe_shutdowns: count(144),
        media_errors: count(160),
    };
    // An empty page means the drive did not answer.
    (health != Health::default()).then_some(health)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_log_page() {
        let mut log = [0u8; 512];
        log[3] = 100;
        log[5] = 7;
        log[48] = 2;
        log[128] = 40;
        log[144] = 3;
        let health = parse(&log).unwrap();
        assert_eq!((health.spare, health.used, health.warning), (100, 7, false));
        assert_eq!(health.written_bytes, 1_024_000);
        assert_eq!((health.power_on_hours, health.unsafe_shutdowns), (40, 3));
        assert!(parse(&[0; 512]).is_none());
        assert!(parse(&[1; 10]).is_none());
    }
}
