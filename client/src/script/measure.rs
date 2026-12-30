//! `measure`: how long each pass takes on the graphics card, as one line that
//! can be compared with that of another run.

use std::time::Duration;

use engine::{Context, GpuTiming};

/// Between two frames of a hidden window while it is measured: often enough that
/// the card does not slow down to save power.
pub const INTERVAL: Duration = Duration::from_millis(7);
/// The engine's own value.
pub const USUAL_INTERVAL: Duration = Duration::from_millis(16);
/// The first frames still have the times from before.
const SKIPPED: usize = 30;

const NAMES: [&str; 22] = [
    "total", "shadow", "lampsh", "depth", "ao", "clouds", "cl.sha", "skyc", "water", "scene",
    "partic", "plumes", "rain", "bloom", "finish", "ui", "c.game", "c.draw", "maps", "waiting",
    "oldest", "own",
];

/// Milliseconds of one frame, in the order of [`NAMES`]. `cl.sha` is a part of `clouds`,
/// and `skyc`, the reflections of the sky, is only in every so many frames: its median is
/// often zero, and it is one cause of uneven frames. Then come the
/// processor's two, and of the shadows at lamps how many maps were drawn, how many are
/// wrong and still wait, and for how many frames the oldest of them has, and the oldest
/// with the own character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample([f32; NAMES.len()]);

impl Sample {
    /// `None` while nothing is measured, or if the card cannot do it.
    pub fn of(ctx: &Context) -> Option<Self> {
        let GpuTiming::Measured(gpu) = ctx.render_stats().gpu else {
            return None;
        };
        let (post, cpu) = (ctx.post_times(), ctx.cpu_times());
        let lights = ctx.local_light_stats();
        let lamps = lights.shadow_time;
        let of = ctx.part_times();
        let elsewhere = post.total() + of.clouds + of.sky_cube + of.water;
        let parts = [
            gpu.total(),
            gpu.shadows.saturating_sub(lamps),
            lamps,
            gpu.depth,
            gpu.ambient_occlusion,
            of.clouds,
            of.cloud_shadows,
            of.sky_cube,
            of.water,
            gpu.scene.saturating_sub(elsewhere),
            post.particles.saturating_sub(of.rain + of.plumes),
            of.plumes,
            of.rain,
            post.bloom,
            post.finish,
            gpu.ui,
            cpu.app + cpu.ui,
            cpu.render,
        ];
        let times = parts.map(|t| t.as_secs_f32() * 1000.0);
        let maps = [
            lights.shadow_maps as f32,
            lights.waiting as f32,
            lights.oldest as f32,
            lights.oldest_own as f32,
        ];
        let mut all = [0.0; NAMES.len()];
        all[..times.len()].copy_from_slice(&times);
        all[times.len()..].copy_from_slice(&maps);
        Some(Self(all))
    }
}

/// Four lines: the mean of the fastest tenth, which another program on the card
/// disturbs least, the median, what one frame of a hundred takes longer than, and the worst.
pub fn table(name: &str, samples: &[Sample]) -> String {
    let samples = samples.get(SKIPPED..).unwrap_or_default();
    if samples.is_empty() {
        return format!("measure {name}: no times");
    }
    let columns: [Vec<f32>; NAMES.len()] = std::array::from_fn(|i| {
        let mut column: Vec<f32> = samples.iter().map(|s| s.0[i]).collect();
        column.sort_unstable_by(f32::total_cmp);
        column
    });
    let best = |column: &Vec<f32>| {
        let tenth = &column[..column.len().div_ceil(10)];
        tenth.iter().sum::<f32>() / tenth.len() as f32
    };
    let line = |kind: &str, value: &dyn Fn(&Vec<f32>) -> f32| {
        let mut line = format!("measure {name:<22} {kind:<6}");
        for (name, column) in NAMES.iter().zip(&columns) {
            line += &format!(" {name} {:.3}", value(column));
        }
        line
    };
    let median = line("median", &|c| c[c.len() / 2]);
    let rare = line("99%", &|c| c[c.len() * 99 / 100]);
    let worst = line("worst", &|c| c[c.len() - 1]);
    let best = line("best", &best);
    format!("{best}\n{rare}\n{worst}\n{median} frames {}", samples.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_tenth_and_the_middle_are_shown() {
        let samples: Vec<_> = (0..SKIPPED + 20)
            .map(|i| Sample([(i as f32 - SKIPPED as f32).max(0.0); NAMES.len()]))
            .collect();
        let text = table("town", &samples);
        assert!(text.contains("best   total 0.500 "), "{text}");
        assert!(text.contains("median total 10.000 "), "{text}");
        assert!(text.ends_with("frames 20"), "{text}");
        assert_eq!(table("town", &samples[..5]), "measure town: no times");
    }
}
