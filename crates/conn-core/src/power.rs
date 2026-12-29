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

#[cfg(test)]
mod tests {
    use super::*;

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
