//! The line of time below the preview: a ruler, one bar for every layer from
//! its start to its end, and the playhead across them.

use engine::egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
};
use vfx::{Effect, LayerKind};

/// Points: the height of the ruler and of the row of a layer.
pub const RULER: f32 = 20.0;
pub const ROW: f32 = 22.0;
/// A bar is never narrower than this, so that it can be clicked.
const NARROWEST: f32 = 4.0;

/// Where the times of an effect are in a rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    pub left: f32,
    pub width: f32,
    /// Seconds: the length of the effect.
    pub length: f64,
}

impl Scale {
    pub fn x(&self, time: f64) -> f32 {
        let part = if self.length > 0.0 {
            (time / self.length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.left + self.width * part as f32
    }

    /// The time at a place, within the effect.
    pub fn time(&self, x: f32) -> f64 {
        if self.width <= 0.0 || !x.is_finite() {
            return 0.0;
        }
        let part = ((x - self.left) / self.width).clamp(0.0, 1.0);
        f64::from(part) * self.length
    }

    /// From where to where the bar of a layer goes.
    pub fn bar(&self, start: f64, length: f64) -> (f32, f32) {
        let from = self.x(start);
        let to = self.x(start + length).max(from + NARROWEST);
        // One that begins at the very end is still seen.
        let over = (to - (self.left + self.width)).max(0.0);
        (from - over, to - over)
    }
}

/// How far apart the marks of the ruler are, in seconds, so that there are
/// about ten of them.
pub fn tick(length: f64) -> f64 {
    const STEPS: [f64; 10] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];
    let fits = STEPS.iter().find(|step| length / **step <= 12.0);
    fits.copied().unwrap_or(120.0)
}

/// The height that all rows need.
pub fn height(layers: usize) -> f32 {
    RULER + ROW * layers as f32
}

/// The row of the layer at this height, counted from the top of the timeline.
pub fn row_at(y: f32, layers: usize) -> Option<usize> {
    let row = ((y - RULER) / ROW).floor();
    (row >= 0.0 && (row as usize) < layers).then_some(row as usize)
}

pub fn color(kind: &LayerKind) -> Color32 {
    match kind {
        LayerKind::Particles(_) => Color32::from_rgb(214, 148, 62),
        LayerKind::Surface(_) => Color32::from_rgb(92, 142, 214),
        LayerKind::Ribbon(_) => Color32::from_rgb(92, 190, 170),
        LayerKind::Light(_) => Color32::from_rgb(214, 200, 96),
        LayerKind::Shake(_) => Color32::from_rgb(190, 110, 190),
        LayerKind::Dim(_) => Color32::from_rgb(112, 104, 150),
        LayerKind::Flash(_) => Color32::from_rgb(236, 232, 214),
        LayerKind::Plume(_) => Color32::from_rgb(150, 150, 158),
        LayerKind::Sound(_) => Color32::from_rgb(120, 200, 120),
        _ => Color32::GRAY,
    }
}

/// What the user did on it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Asked {
    /// Go to this time.
    pub seek: Option<f64>,
    /// Show this layer alone, or all again.
    pub solo: Option<usize>,
}

/// Draws the timeline into the width that is left and reports clicks.
pub fn show(ui: &mut Ui, effect: &Effect, time: f64, solo: Option<usize>) -> Asked {
    let mut asked = Asked::default();
    let width = ui.available_width().max(120.0);
    let size = vec2(width, height(effect.layers.len()));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    // The names of the layers are at the left; the times begin after them.
    let names = (width * 0.16).clamp(120.0, 260.0);
    let scale = Scale {
        left: rect.left() + names,
        width: (rect.width() - names - 8.0).max(1.0),
        length: effect.length,
    };
    let painter = ui.painter_at(rect);
    let faint = ui.visuals().weak_text_color();
    let text = ui.visuals().text_color();
    let small = FontId::proportional(12.0);

    // The ruler.
    let step = tick(effect.length);
    let mut mark = 0.0;
    while mark <= effect.length + 1e-9 {
        let x = scale.x(mark);
        let line = Stroke::new(1.0, faint.gamma_multiply(0.35));
        painter.line_segment(
            [pos2(x, rect.top() + RULER - 5.0), pos2(x, rect.bottom())],
            line,
        );
        let label = format!("{mark:.2}");
        let label = label.trim_end_matches('0').trim_end_matches('.').to_owned();
        let at = pos2(x + 3.0, rect.top() + 1.0);
        painter.text(at, Align2::LEFT_TOP, label, small.clone(), faint);
        mark += step;
    }

    for (number, layer) in effect.layers.iter().enumerate() {
        let top = rect.top() + RULER + ROW * number as f32;
        let alone = solo == Some(number);
        let dimmed = !layer.enabled || solo.is_some_and(|solo| solo != number);
        let name_color = if dimmed { faint } else { text };
        let name = format!("{}  ({})", layer.name, layer.kind.name());
        let clip = Rect::from_min_max(pos2(rect.left(), top), pos2(scale.left - 6.0, top + ROW));
        painter.with_clip_rect(clip).text(
            pos2(rect.left() + 4.0, top + ROW * 0.5),
            Align2::LEFT_CENTER,
            name,
            small.clone(),
            name_color,
        );
        let (from, to) = scale.bar(layer.start, layer.length);
        let bar = Rect::from_min_max(pos2(from, top + 3.0), pos2(to, top + ROW - 3.0));
        let mut fill = color(&layer.kind);
        if dimmed {
            fill = fill.gamma_multiply(0.3);
        }
        painter.rect_filled(bar, CornerRadius::same(3), fill);
        if alone {
            let rim = Stroke::new(2.0, Color32::WHITE);
            painter.rect_stroke(bar, CornerRadius::same(3), rim, StrokeKind::Outside);
        }
    }

    // The playhead.
    let x = scale.x(time);
    let head = Stroke::new(2.0, Color32::from_rgb(255, 92, 92));
    painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], head);
    painter.circle_filled(pos2(x, rect.top() + 4.0), 4.0, head.color);

    let pointer: Option<Pos2> = response.interact_pointer_pos();
    let on_ruler = |at: Pos2| at.y - rect.top() < RULER;
    if let Some(at) = pointer {
        // Dragging anywhere scrubs; a click scrubs only on the ruler.
        if response.dragged() || (response.clicked() && on_ruler(at)) {
            asked.seek = Some(scale.time(at.x));
        } else if response.clicked() {
            asked.solo = row_at(at.y - rect.top(), effect.layers.len());
        }
    }
    if let Some(at) = response.hover_pos() {
        if let Some(row) = row_at(at.y - rect.top(), effect.layers.len()) {
            let layer = &effect.layers[row];
            let hint = format!(
                "{} ({}): {:.2} s to {:.2} s\nClick: show only this layer, or all again. Drag: go to a time.",
                layer.name,
                layer.kind.name(),
                layer.start,
                layer.start + layer.length
            );
            response.on_hover_text_at_pointer(hint);
        }
    }
    asked
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALE: Scale = Scale {
        left: 100.0,
        width: 400.0,
        length: 8.0,
    };

    #[test]
    fn times_and_places_fit_each_other() {
        assert_eq!(SCALE.x(0.0), 100.0);
        assert_eq!(SCALE.x(4.0), 300.0);
        assert_eq!(SCALE.x(8.0), 500.0);
        // Beyond the ends is the end.
        assert_eq!(SCALE.x(20.0), 500.0);
        assert_eq!(SCALE.x(-1.0), 100.0);
        assert_eq!(SCALE.time(300.0), 4.0);
        assert_eq!(SCALE.time(0.0), 0.0);
        assert_eq!(SCALE.time(9000.0), 8.0);
        assert_eq!(SCALE.time(f32::NAN), 0.0);
        for time in [0.0, 0.3, 2.5, 7.9] {
            assert!((SCALE.time(SCALE.x(time)) - time).abs() < 1e-4);
        }
        let nothing = Scale {
            width: 0.0,
            length: 0.0,
            ..SCALE
        };
        assert_eq!((nothing.x(1.0), nothing.time(200.0)), (100.0, 0.0));
    }

    #[test]
    fn a_bar_goes_from_the_start_of_its_layer_to_its_end() {
        assert_eq!(SCALE.bar(2.0, 4.0), (200.0, 400.0));
        assert_eq!(SCALE.bar(0.0, 8.0), (100.0, 500.0));
        // A flash is still wide enough to click, and stays inside.
        let (from, to) = SCALE.bar(1.0, 0.01);
        assert_eq!((from, to - from), (150.0, NARROWEST));
        let (from, to) = SCALE.bar(7.99, 0.01);
        assert!(to <= 500.0 && (to - from - NARROWEST).abs() < 1e-3);
    }

    #[test]
    fn rows_are_found_below_the_ruler() {
        assert_eq!(row_at(5.0, 3), None);
        assert_eq!(row_at(RULER + 1.0, 3), Some(0));
        assert_eq!(row_at(RULER + ROW * 2.5, 3), Some(2));
        assert_eq!(row_at(RULER + ROW * 3.1, 3), None);
        assert_eq!(row_at(RULER + 1.0, 0), None);
        assert_eq!(height(4), RULER + 4.0 * ROW);
    }

    #[test]
    fn the_ruler_has_about_ten_marks() {
        for (length, step) in [
            (0.5, 0.05),
            (1.0, 0.1),
            (9.4, 1.0),
            (30.0, 5.0),
            (600.0, 60.0),
        ] {
            assert_eq!(tick(length), step, "for {length} s");
        }
    }
}
