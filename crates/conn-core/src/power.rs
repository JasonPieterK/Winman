//! A Windows power plan.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub id: u128,
    pub name: String,
}

/// The graphics card's power limit, in milliwatts. Conn only lowers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardPower {
    pub min: u32,
    pub default: u32,
    pub now: u32,
}

impl CardPower {
    /// The choices offered, as percentages of the default that the card takes.
    pub fn steps(&self) -> Vec<(u32, u32)> {
        [100, 90, 80, 70, 60, 50]
            .into_iter()
            .map(|p| (p, (u64::from(self.default) * u64::from(p) / 100) as u32))
            .filter(|(_, mw)| *mw >= self.min)
            .collect()
    }
}

/// How far the card's clock is turned down, and how far it can be, in MHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardClock {
    pub lower: u32,
    pub most: u32,
}

impl CardClock {
    /// The choices offered, in MHz below the card's own clock.
    pub fn steps(&self) -> Vec<u32> {
        [0, 100, 200, 300, 500]
            .into_iter()
            .filter(|mhz| *mhz <= self.most)
            .collect()
    }
}

/// The offset to write, in kHz, to run `mhz` below the card's own clock. It is
/// never above what was there `before`, so it can only slow the card.
pub fn lowered(before: i32, least: i32, mhz: u32) -> i32 {
    let wanted = -i32::try_from(mhz.min(1000)).unwrap_or(0) * 1000;
    wanted.max(least).min(before)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_is_only_ever_lowered() {
        assert_eq!(lowered(0, -1_000_000, 300), -300_000);
        assert_eq!(lowered(0, -200_000, 500), -200_000);
        // Your own overclock is taken off too, and your own underclock kept.
        assert_eq!(lowered(100_000, -1_000_000, 100), -100_000);
        assert_eq!(lowered(-400_000, -1_000_000, 100), -400_000);
    }

    #[test]
    fn power_is_never_above_the_default() {
        let card = CardPower {
            min: 125_000,
            default: 250_000,
            now: 250_000,
        };
        let steps = card.steps();
        assert_eq!(steps.first(), Some(&(100, 250_000)));
        assert_eq!(steps.last(), Some(&(50, 125_000)));
        assert!(steps.iter().all(|(_, mw)| *mw <= card.default));
    }
}
