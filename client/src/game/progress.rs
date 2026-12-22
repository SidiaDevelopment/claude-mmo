//! Experience as shown on the bar.

use protocol::SelfStats;

/// How full the experience bar is, 0..=1. Full at the highest level, where
/// the server says that nothing more is needed.
pub fn xp_fraction(stats: &SelfStats) -> f32 {
    if stats.xp_next == 0 {
        return 1.0;
    }
    (f64::from(stats.xp) / f64::from(stats.xp_next)).clamp(0.0, 1.0) as f32
}

pub fn xp_text(stats: &SelfStats) -> String {
    if stats.xp_next == 0 {
        "Highest level".to_owned()
    } else {
        format!("{} / {} XP", stats.xp, stats.xp_next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::stats;

    #[test]
    fn the_bar_follows_the_server() {
        let at = |xp, xp_next| SelfStats {
            xp,
            xp_next,
            ..stats()
        };
        assert_eq!(xp_fraction(&at(0, 100)), 0.0);
        assert_eq!(xp_fraction(&at(55, 220)), 0.25);
        assert_eq!(xp_fraction(&at(500, 220)), 1.0, "never over the edge");
        assert_eq!(xp_text(&at(55, 220)), "55 / 220 XP");
    }

    #[test]
    fn the_highest_level_needs_no_more() {
        let top = SelfStats {
            level: 10,
            xp: 0,
            xp_next: 0,
            ..stats()
        };
        assert_eq!(xp_fraction(&top), 1.0);
        assert_eq!(xp_text(&top), "Highest level");
    }
}
