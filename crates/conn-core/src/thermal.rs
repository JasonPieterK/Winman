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

/// The processor's family and model, with the extended parts added in.
#[cfg(target_arch = "x86_64")]
pub fn processor() -> Option<(u32, u32)> {
    #[allow(unused_unsafe)]
    // SAFETY: every x86-64 processor answers leaf 1.
    let eax = unsafe { std::arch::x86_64::__cpuid(1) }.eax;
    let mut family = (eax >> 8) & 0xF;
    let mut model = (eax >> 4) & 0xF;
    if family == 6 || family == 0xF {
        model |= ((eax >> 16) & 0xF) << 4;
    }
    if family == 0xF {
        family += (eax >> 20) & 0xFF;
    }
    Some((family, model))
}

#[cfg(not(target_arch = "x86_64"))]
pub fn processor() -> Option<(u32, u32)> {
    None
}

/// Intel: one core's `IA32_THERM_STATUS`, which also says whether it is valid.
pub fn intel_core(target: u64, status: u64) -> Option<f32> {
    if status & 0x8000_0000 == 0 {
        return None;
    }
    intel(target, status)
}

/// Where the temperature of each chiplet (CCD) of an AMD Zen starts, in the
/// same register space as the package temperature.
pub fn ccd_start(family: u32, model: u32) -> Option<u32> {
    let newer = matches!(model, 0x10..=0x1F | 0x60..=0x7F | 0xA0..=0xAF);
    match family {
        0x17 => Some(0x0005_9954),
        0x19 if !newer => Some(0x0005_9954),
        0x19 | 0x1A => Some(0x0005_9B08),
        _ => None,
    }
}

/// One chiplet's temperature, in eighths of a degree from -49.
pub fn amd_ccd(register: u64) -> Option<f32> {
    if register & 0x800 == 0 {
        return None;
    }
    let degrees = (register & 0x7FF) as f32 * 0.125 - 49.0;
    (degrees > 0.0 && degrees < 130.0).then_some(degrees)
}

/// The package power limits an Intel processor is set to, in watts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerLimits {
    /// The long-term limit, when switched on.
    pub long: Option<f32>,
    /// The short-term limit, when switched on.
    pub short: Option<f32>,
    /// The maker's design power.
    pub design: Option<f32>,
}

/// From `MSR_RAPL_POWER_UNIT`, `MSR_PKG_POWER_LIMIT` and
/// `MSR_PKG_POWER_INFO`.
pub fn intel_limits(unit: u64, limit: u64, info: u64) -> Option<PowerLimits> {
    let step = 1.0 / (1u32 << (unit & 0xF)) as f32;
    let watts = |raw: u64| {
        let watts = (raw & 0x7FFF) as f32 * step;
        (watts > 0.0 && watts < 2000.0).then_some(watts)
    };
    let found = PowerLimits {
        long: watts(limit).filter(|_| limit & (1 << 15) != 0),
        short: watts(limit >> 32).filter(|_| limit & (1 << 47) != 0),
        design: watts(info),
    };
    (found.long.is_some() || found.short.is_some() || found.design.is_some()).then_some(found)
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

    #[test]
    fn cores_chiplets_and_limits_are_decoded() {
        assert_eq!(intel_core(100 << 16, 0x8000_0000 | (30 << 16)), Some(70.0));
        assert_eq!(intel_core(100 << 16, 30 << 16), None);
        assert_eq!(ccd_start(0x19, 0x21), Some(0x59954));
        assert_eq!(ccd_start(0x19, 0x61), Some(0x59B08));
        assert_eq!(ccd_start(6, 0x97), None);
        // 60 degrees: (60 + 49) * 8.
        assert_eq!(amd_ccd(0x800 | 872), Some(60.0));
        assert_eq!(amd_ccd(872), None);
        // Eighths of a watt: 125 W long, 190 W short, 125 W design.
        let limit = (1000 | (1 << 15)) | ((1520 | (1 << 15)) << 32);
        assert_eq!(
            intel_limits(3, limit, 1000),
            Some(PowerLimits {
                long: Some(125.0),
                short: Some(190.0),
                design: Some(125.0)
            })
        );
        assert_eq!(intel_limits(3, 0, 0), None);
    }
}
