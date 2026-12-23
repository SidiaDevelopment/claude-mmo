//! The performance window: a table of numbers for whoever wonders why it is
//! slow. It only shows; the mouse goes through it.

use std::time::Duration;

use engine::egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Ui};
use engine::{DisplayInfo, GpuTiming, LocalLightStats, PostTimes, RenderStats, SurroundingsStats};

use super::theme;
use crate::game::prediction::Corrections;
use crate::performance::{
    FrameSummary, FrameTimes, Performance, Rate, Report, BARS, GRAPH_SECONDS,
};

const WIDTH: f32 = 352.0;
const LABEL_WIDTH: usize = 11;
const TEXT: f32 = 11.0;
const GRAPH_HEIGHT: f32 = 36.0;
/// Beside the player's own frame, below that of the target: where it goes while
/// something else is at the right edge.
const LEFT: egui::Vec2 = vec2(262.0, 84.0);
const RIGHT: egui::Vec2 = vec2(-12.0, 84.0);
/// The top of the graph is at least this many seconds.
const GRAPH_TOP: f32 = 1.0 / 60.0;

enum Line {
    Title(&'static str),
    Row(String),
    Graph {
        times: Box<[f32; BARS]>,
        /// Seconds.
        top: f32,
    },
}

/// What is shown until the next renewal.
#[derive(Default)]
pub struct PerformanceWindow {
    lines: Vec<Line>,
}

/// What the window shows besides the collected numbers.
pub struct Sources<'a> {
    pub stats: &'a RenderStats,
    pub display: &'a DisplayInfo,
    /// Parts of the time for the scene, in the last frame.
    pub post: PostTimes,
    /// Alive, in view or not.
    pub particles: usize,
    pub lights: LocalLightStats,
    pub clouds: Duration,
    pub water: Duration,
    pub lighting: SurroundingsStats,
    /// `None` outside the world.
    pub corrections: Option<Corrections>,
}

impl PerformanceWindow {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn renew(&mut self, performance: &mut Performance, sources: &Sources) {
        self.lines.clear();
        let report = &performance.report;
        self.title("FRAMES, last 10 s");
        if let Some(summary) = performance.frames.summary() {
            self.frames(&summary);
        }
        self.graph(&performance.frames);
        self.costs(report);
        self.post(&sources.post);
        self.scene(sources.stats);
        self.particles(sources);
        self.lights(&sources.lights);
        self.row("clouds", format!("{} of scene", millis(sources.clouds)));
        self.row("water", format!("{} of scene", millis(sources.water)));
        self.lighting(&sources.lighting);
        self.display(sources.display);
        self.network(report, sources.corrections);
    }

    fn lighting(&mut self, stats: &SurroundingsStats) {
        let [x, y, z] = stats.cells;
        let value = format!(
            "{x} x {y} x {z} cells of {:.2} m, {:.1} MB",
            stats.cell,
            stats.bytes as f64 / 1e6
        );
        self.row("lighting", value);
    }

    fn title(&mut self, title: &'static str) {
        self.lines.push(Line::Title(title));
    }

    fn row(&mut self, label: &str, value: impl std::fmt::Display) {
        self.lines
            .push(Line::Row(format!("{label:<LABEL_WIDTH$}{value}")));
    }

    fn frames(&mut self, s: &FrameSummary) {
        let ms = |seconds: f32| seconds * 1000.0;
        self.row(
            "average",
            format!("{:.0} fps, {:.2} ms", 1.0 / s.average, ms(s.average)),
        );
        self.row(
            "95 / 99 %",
            format!("{:.2} / {:.2} ms", ms(s.p95), ms(s.p99)),
        );
        self.row(
            "1 % low",
            format!(
                "{:.0} fps, 0.1 % low {:.0} fps",
                1.0 / s.slowest_1,
                1.0 / s.slowest_01
            ),
        );
        self.row("worst", format!("{:.2} ms", ms(s.worst)));
    }

    fn graph(&mut self, frames: &FrameTimes) {
        let times = Box::new(frames.graph());
        let top = times.iter().copied().fold(GRAPH_TOP, f32::max);
        self.row(
            "graph",
            format!("{GRAPH_SECONDS:.0} s, up to {:.1} ms", top * 1000.0),
        );
        self.lines.push(Line::Graph { times, top });
    }

    fn costs(&mut self, report: &Report) {
        let costs = &report.costs;
        self.title("PROCESSOR, per frame");
        self.row("game", millis(costs.game));
        self.row("UI", millis(costs.ui));
        self.row("rendering", millis(costs.render));
        self.row("to window", millis(costs.present));
        self.row(
            "client",
            report.process.map_or("not available".into(), |cores| {
                format!("{:.0} % of one core", cores * 100.0)
            }),
        );
        self.title("GRAPHICS CARD, per frame");
        match costs.gpu {
            GpuTiming::Measured(gpu) => {
                self.row("total", millis(gpu.total()));
                self.row("shadows", millis(gpu.shadows));
                self.row("depth", millis(gpu.depth));
                self.row("occlusion", millis(gpu.ambient_occlusion));
                self.row("scene", millis(gpu.scene));
                self.row("UI", millis(gpu.ui));
            }
            GpuTiming::Unsupported => self.row("total", "not supported"),
            GpuTiming::Off | GpuTiming::Pending => self.row("total", "measuring..."),
        }
    }

    /// Follows the costs of the graphics card, which include it.
    fn post(&mut self, times: &PostTimes) {
        self.row(
            " particles",
            format!("{} of scene", millis(times.particles)),
        );
        self.row(" glow", format!("{} of scene", millis(times.bloom)));
        self.row(" finish", format!("{} of scene", millis(times.finish)));
    }

    fn lights(&mut self, lights: &LocalLightStats) {
        self.row(
            "lights",
            format!(
                "{} of {} in view, {} with shadows ({})",
                lights.seen,
                lights.lights,
                lights.shadowed,
                millis(lights.shadow_time)
            ),
        );
    }

    fn particles(&mut self, sources: &Sources) {
        let drawn = sources.stats.particles.instances;
        self.row(
            "particles",
            format!("{} alive, {drawn} in view", sources.particles),
        );
    }

    fn scene(&mut self, stats: &RenderStats) {
        self.title("SCENE      all: world + shadows + depth + UI");
        let passes = [stats.scene, stats.shadows, stats.depth, stats.ui];
        let all = stats.scene + stats.shadows + stats.depth + stats.ui;
        let split = |count: fn(&engine::PassStats) -> u64| {
            let [scene, shadows, depth, ui] = passes.each_ref().map(|p| short(count(p)));
            format!(
                "{}: {scene} + {shadows} + {depth} + {ui}",
                short(count(&all))
            )
        };
        self.row("draw calls", split(|p| p.draw_calls as u64));
        self.row("instances", split(|p| p.instances as u64));
        self.row("triangles", split(|p| p.triangles));
        self.row("vertices", split(|p| p.vertices));
        if stats.grass.draw_calls > 0 {
            let grass = &stats.grass;
            self.row(
                "+ grass",
                format!(
                    "{} draws, {} plants, {} triangles",
                    grass.draw_calls,
                    short(grass.instances as u64),
                    short(grass.triangles)
                ),
            );
        }
        self.row(
            "in view",
            format!("{}, culled {}", stats.scene.instances, stats.culled),
        );
        self.row(
            "meshes",
            format!("{} loaded, {} drawn", stats.meshes, stats.meshes_drawn),
        );
        self.row(
            "textures",
            format!("{} loaded, {} bound", stats.textures, stats.textures_bound),
        );
        self.row(
            "memory",
            format!(
                "~{} textures, ~{} buffers",
                bytes(stats.texture_bytes as f64),
                bytes(stats.buffer_bytes as f64)
            ),
        );
    }

    fn display(&mut self, info: &DisplayInfo) {
        self.title("WINDOW");
        let rate = info.refresh_rate;
        let rate = rate.map_or("monitor unknown".into(), |hz| format!("monitor {hz:.0} Hz"));
        self.row("size", format!("{} x {}, {rate}", info.size.0, info.size.1));
        let vsync = match (info.presented, info.vsync) {
            (false, _) => "nothing is shown, window hidden".into(),
            (true, true) => format!("on ({})", info.present_mode),
            (true, false) => format!("off ({})", info.present_mode),
        };
        self.row("vsync", vsync);
        self.row("adapter", &info.adapter);
        self.row("interface", &info.backend);
    }

    fn network(&mut self, report: &Report, corrections: Option<Corrections>) {
        self.title("NETWORK");
        match &report.connection {
            None => self.row("ping", "no connection"),
            Some(c) => {
                self.row(
                    "ping",
                    format!(
                        "{:.0} ms, average {:.0}, worst {:.0}",
                        c.ping.as_secs_f64() * 1000.0,
                        c.average_ping.as_secs_f64() * 1000.0,
                        c.worst_ping.as_secs_f64() * 1000.0
                    ),
                );
                let (received, sent) = match c.rates {
                    Some((received, sent)) => (per_second(received), per_second(sent)),
                    None => ("measuring...".into(), "measuring...".into()),
                };
                self.row("received", received);
                self.row("sent", sent);
                self.row(
                    "lost",
                    format!("{} of {} packets sent", c.packets_lost, c.packets_sent),
                );
            }
        }
        self.row("updates", format!("{:.1} / s", report.updates));
        if let Some(c) = corrections {
            self.row(
                "corrected",
                if c.count == 0 {
                    format!("never, of {} moves", c.acks)
                } else {
                    format!("{:.2} m last, {} of {} moves", c.last, c.count, c.acks)
                },
            );
        }
    }

    /// `right_is_free`: nothing else is at the right edge.
    pub fn show(&self, ctx: &egui::Context, right_is_free: bool) {
        let (corner, offset) = if right_is_free {
            (Align2::RIGHT_TOP, RIGHT)
        } else {
            (Align2::LEFT_TOP, LEFT)
        };
        egui::Area::new(egui::Id::unique("performance"))
            // In front of the options page, where it is switched on.
            .order(egui::Order::Tooltip)
            .anchor(corner, offset)
            .interactable(false)
            .show(ctx, |ui| {
                theme::panel()
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_width(WIDTH);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for line in &self.lines {
                            line.show(ui);
                        }
                    });
            });
    }
}

impl Line {
    fn show(&self, ui: &mut Ui) {
        let label = |ui: &mut Ui, text: &str, color| {
            let text = RichText::new(text).monospace().size(TEXT).color(color);
            ui.add(egui::Label::new(text).selectable(false).truncate());
        };
        match self {
            Self::Title(title) => {
                ui.add_space(3.0);
                label(ui, title, theme::GOLD);
            }
            Self::Row(text) => label(ui, text, Color32::from_gray(225)),
            Self::Graph { times, top } => graph(ui, times, *top),
        }
    }
}

fn graph(ui: &mut Ui, times: &[f32; BARS], top: f32) {
    ui.add_space(2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, GRAPH_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_black_alpha(120));
    let width = rect.width() / BARS as f32;
    for (i, time) in times.iter().enumerate() {
        let left = rect.left() + i as f32 * width;
        let height = time / top * rect.height();
        let bar = Rect::from_min_max(
            pos2(left, rect.bottom() - height),
            pos2(left + width, rect.bottom()),
        );
        painter.rect_filled(bar, 0.0, theme::EXPERIENCE);
    }
}

fn millis(time: Duration) -> String {
    format!("{:.2} ms", time.as_secs_f64() * 1000.0)
}

fn per_second(rate: Rate) -> String {
    format!("{:.0} datagrams/s, {}/s", rate.datagrams, bytes(rate.bytes))
}

fn bytes(bytes: f64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0 && value < 100.0);
    format!("{value:.digits$} {}", UNITS[unit])
}

fn short(count: u64) -> String {
    match count {
        0..10_000 => count.to_string(),
        10_000..1_000_000 => format!("{:.1}k", count as f64 / 1e3),
        _ => format!("{:.2}M", count as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(bytes(999.0), "999 B");
        assert_eq!(bytes(1000.0), "1.0 KB");
        assert_eq!(bytes(300.0 * 1024.0 * 1024.0), "300 MB");
        assert_eq!(short(9_999), "9999");
        assert_eq!(short(12_345), "12.3k");
        assert_eq!(short(2_500_000), "2.50M");
    }

    #[test]
    fn it_says_what_is_not_there_and_lets_the_mouse_through() {
        let mut performance = Performance::default();
        performance.frames.push(0.01);
        performance.report.costs.gpu = GpuTiming::Unsupported;
        let mut window = PerformanceWindow::default();
        let display = DisplayInfo {
            size: (1280, 720),
            presented: true,
            vsync: true,
            present_mode: "Fifo".into(),
            refresh_rate: None,
            adapter: "Card".into(),
            backend: "Vulkan".into(),
            backend_override: None,
        };
        let sources = Sources {
            stats: &RenderStats::default(),
            post: PostTimes::default(),
            particles: 0,
            lights: LocalLightStats::default(),
            clouds: Duration::ZERO,
            water: Duration::ZERO,
            display: &display,
            lighting: SurroundingsStats::default(),
            corrections: None,
        };
        window.renew(&mut performance, &sources);
        let rows: Vec<&str> = window
            .lines
            .iter()
            .filter_map(|line| match line {
                Line::Row(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let has = |text| rows.iter().any(|row| row.contains(text));
        assert!(has("not supported") && has("no connection") && has("monitor unknown"));

        let ctx = egui::Context::default();
        for _ in 0..3 {
            ctx.begin_pass(egui::RawInput::default());
            window.show(&ctx, false);
            ctx.end_pass().textures_delta.clear();
        }
        let under_mouse = ctx.layer_id_at((LEFT + vec2(20.0, 20.0)).to_pos2());
        assert!(under_mouse.is_none_or(|layer| layer.order != egui::Order::Tooltip));
    }
}
