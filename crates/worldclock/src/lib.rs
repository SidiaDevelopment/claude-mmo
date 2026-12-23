//! What everybody must agree on about time: the hour of the day and the weather, both
//! functions of world time (docs/architecture.md, section 22). World time is the wall
//! clock of the server in seconds since 1970. Knows neither network, database nor engine.

pub mod weather;

/// The sun is below the horizon from the first of these hours until the second.
const NIGHT: (f64, f64) = (18.0, 6.0);

/// Days of the world since world time 0, which was a midnight. `day_minutes`: real
/// minutes that one day lasts, `[world] day_minutes` of data/game.toml.
pub fn days(world_time: f64, day_minutes: u32) -> f64 {
    if world_time.is_finite() {
        world_time / (f64::from(day_minutes.max(1)) * 60.0)
    } else {
        0.0
    }
}

/// Hour of the day, from 0 to just below 24.
pub fn hour(world_time: f64, day_minutes: u32) -> f64 {
    let hour = days(world_time, day_minutes).rem_euclid(1.0) * 24.0;
    // Just before midnight the remainder can be rounded up to a whole day.
    if hour < 24.0 {
        hour
    } else {
        0.0
    }
}

/// Whether it is night at an hour of the day.
pub fn is_night(hour: f64) -> bool {
    hour >= NIGHT.0 || hour < NIGHT.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_lasts_as_long_as_it_is_told() {
        assert_eq!(hour(0.0, 60), 0.0);
        assert_eq!(hour(1800.0, 60), 12.0);
        assert_eq!(hour(3600.0, 60), 0.0);
        assert_eq!(hour(1800.0, 120), 6.0);
        assert_eq!(days(5400.0, 60), 1.5);
        // As big as it really is: 500,000 days of an hour each.
        assert_eq!(hour(1.8e9, 60), 0.0);
        assert!((hour(1.8e9 + 0.05, 60) - 0.05 / 150.0).abs() < 1e-6);
    }

    #[test]
    fn odd_times_are_an_hour_too() {
        for time in [-1.0, -1e-12, f64::NAN, f64::INFINITY, 1e300] {
            for minutes in [0, 1, u32::MAX] {
                let hour = hour(time, minutes);
                assert!((0.0..24.0).contains(&hour), "{time} {minutes}: {hour}");
            }
        }
    }

    #[test]
    fn night_goes_over_midnight() {
        let nights = [0.0, 5.9, 6.0, 12.0, 17.9, 18.0, 23.9].map(is_night);
        assert_eq!(nights, [true, true, false, false, false, true, true]);
    }
}
