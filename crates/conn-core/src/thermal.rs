//! Turning a processor's own sensor registers into degrees.

/// Where the processor temperature can be had from, or why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sensor {
    /// The user has not switched it on.
    #[default]
    Off,
    NoDriver,
    NeedsAdmin,
    /// The signed module file for this processor is not beside Conn.
    NoModule,
    /// Not an Intel processor or an AMD Zen one.
    Unsupported,
    Refused,
    Reading,
}

impl Sensor {
    pub fn words(self) -> &'static str {
        match self {
            Sensor::Off => "Off.",
            Sensor::NoDriver => "The PawnIO driver is not installed.",
            Sensor::NeedsAdmin => "Run Conn as administrator to read it.",
            Sensor::NoModule => {
                "The sensor module file is missing. Keep the .bin files from the download beside conn.exe."
            }
            Sensor::Unsupported => "This processor is not supported.",
            Sensor::Refused => "The driver refused. Install the newest PawnIO.",
            Sensor::Reading => "Reading the processor's own sensor.",
        }
    }
}

/// Intel: `IA32_PACKAGE_THERM_STATUS` counts down from the limit held in
/// `MSR_TEMPERATURE_TARGET`.
pub fn intel(target: u64, status: u64) -> Option<f32> {
    let limit = match (target >> 16) & 0xFF {
        0 => 100,
        limit => limit,
    };
    let below = (status >> 16) & 0x7F;
    let degrees = limit.checked_sub(below)?;
    (degrees > 0 && degrees < 130).then_some(degrees as f32)
}

/// AMD Zen: the current control temperature register, in eighths of a degree,
/// on a scale that may start at -49.
pub fn amd(register: u64) -> Option<f32> {
    let mut degrees = ((register >> 21) & 0x7FF) as f32 * 0.125;
    if register & 0x8_0000 != 0 || register & 0x3_0000 == 0x3_0000 {
        degrees -= 49.0;
    }
    (degrees > 0.0 && degrees < 130.0).then_some(degrees)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_become_degrees() {
        assert_eq!(intel(100 << 16, 40 << 16), Some(60.0));
        assert_eq!(intel(0, 55 << 16), Some(45.0));
        assert_eq!(intel(90 << 16, 120 << 16), None);
        // 60.5 degrees on the plain scale.
        assert_eq!(amd(484 << 21), Some(60.5));
        // The same on the scale that starts at -49.
        assert_eq!(amd((876 << 21) | 0x8_0000), Some(60.5));
        assert_eq!(amd(0), None);
    }
}
