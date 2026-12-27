//! What is seen first after the start: the name of the game, letter by letter, over a dark
//! window. Behind it the map of the login screen is loaded. Then the name goes to its place
//! above the form, and the map comes out of the dark.

use engine::egui::{self, vec2};

use super::backdrop;
use crate::ui::theme;

/// Seconds until the name leaves the middle, also if the map is there before.
const LEAST: f32 = 2.0;
/// And at most, if it takes longer.
const MOST: f32 = 5.0;
/// Seconds in which the name goes to its place.
const LEAVE: f32 = 0.6;
/// A frame counts for no more than this. The first ones take long, and what
/// happens in them would not be seen.
const LONGEST_FRAME: f32 = 0.05;
/// When the first letter begins to show, how much later each other one does, and
/// how long one takes.
const LETTERS: (f32, f32, f32) = (0.15, 0.25, 0.5);
/// When the line below the name begins to grow, and for how long.
const LINE: (f32, f32) = (0.85, 0.7);
/// The name leaves only after so many frames with the map behind it: the first ones take long.
const SETTLED: u32 = 5;
/// So many times as large as above the form is the name in the middle.
const LARGE: f32 = 2.2;

#[derive(Debug, Default)]
pub struct Intro {
    age: f32,
    /// Frames with the map behind it.
    drawn: u32,
    /// How long the name has been on its way.
    leaving: Option<f32>,
}

impl Intro {
    /// `ready`: the map is there. Returns whether the intro goes on.
    pub fn advance(&mut self, dt: f32, ready: bool) -> bool {
        let dt = dt.min(LONGEST_FRAME);
        self.age += dt;
        // While something moves everybody would see that the first frame of the map takes long.
        if ready && self.age >= LINE.0 + LINE.1 {
            self.drawn += 1;
        }
        let settled = self.drawn > SETTLED;
        match &mut self.leaving {
            Some(since) => *since += dt,
            None if self.age >= MOST || (settled && self.age >= LEAST) => self.leaving = Some(0.0),
            None => {}
        }
        self.leaving.is_none_or(|since| since < LEAVE)
    }

    /// Whether the map is to be drawn behind it, where nobody sees it yet.
    pub fn draws_map(&self) -> bool {
        self.drawn > 0 || self.is_leaving()
    }

    /// Whether the name is on its way: soon the form is there.
    pub fn is_leaving(&self) -> bool {
        self.leaving.is_some()
    }

    /// In front of the backdrop without its title.
    pub fn show(&self, egui: &egui::Context) {
        let painter = egui.layer_painter(egui::LayerId::background());
        let all = egui.content_rect();
        let gone = eased(self.leaving.unwrap_or(0.0) / LEAVE);
        painter.rect_filled(all, 0.0, backdrop::DARK.gamma_multiply(1.0 - gone));
        let (first, later, long) = LETTERS;
        let letter = |i: u8| eased((self.age - first - later * f32::from(i)) / long);
        let at = all.center().lerp(backdrop::title_place(all), gone);
        let large = egui::lerp(LARGE..=1.0, gone);
        backdrop::title(&painter, at, large, [0, 1, 2].map(letter));
        let line = eased((self.age - LINE.0) / LINE.1);
        // Gone before the name gets to the form.
        let opacity = line * (1.0 - 2.0 * gone).max(0.0);
        if opacity > 0.0 {
            let below = at + vec2(0.0, 44.0 * large);
            underline(&painter, below, egui::lerp(30.0..=230.0, line), opacity);
        }
    }
}

/// As [`theme::ornament`], but for a whole window: that one is too thin to be seen here.
/// `reach`: from the middle to each end.
fn underline(painter: &egui::Painter, middle: egui::Pos2, reach: f32, opacity: f32) {
    let metal = theme::TRIM_LIGHT.gamma_multiply(opacity);
    let none = egui::Color32::TRANSPARENT;
    let (gap, half) = (18.0, 1.5);
    let line = |from: f32, to: f32| {
        egui::Rect::from_min_max(middle + vec2(from, -half), middle + vec2(to, half))
    };
    painter.add(theme::sideways(line(-reach, -gap), none, metal));
    painter.add(theme::sideways(line(gap, reach), metal, none));
    let corners = [
        vec2(-8.0, 0.0),
        vec2(0.0, -8.0),
        vec2(8.0, 0.0),
        vec2(0.0, 8.0),
    ];
    let diamond = corners.map(|corner| middle + corner).to_vec();
    painter.add(egui::Shape::convex_polygon(
        diamond,
        metal,
        egui::Stroke::NONE,
    ));
}

/// From 0 to 1, slowly at both ends.
fn eased(part: f32) -> f32 {
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds until it is over, if the map is there after `ready`.
    fn takes(ready: f32) -> f32 {
        let mut intro = Intro::default();
        let mut time = 0.0;
        while intro.advance(0.01, time >= ready) {
            time += 0.01;
        }
        time
    }

    #[test]
    fn it_has_a_shortest_and_a_longest_time() {
        let near = |time: f32, expected: f32| (time - expected).abs() < 0.05;
        assert!(near(takes(0.0), LEAST + LEAVE), "{}", takes(0.0));
        let late = 3.0 + 0.01 * SETTLED as f32 + LEAVE;
        assert!(near(takes(3.0), late), "{}", takes(3.0));
        assert!(near(takes(60.0), MOST + LEAVE), "{}", takes(60.0));
    }

    #[test]
    fn the_map_is_first_drawn_while_nothing_moves() {
        let first_drawn = |ready: f32| {
            let mut intro = Intro::default();
            while !intro.draws_map() {
                intro.advance(0.01, intro.age >= ready);
            }
            assert!(!intro.is_leaving(), "ready after {ready}");
            intro.age
        };
        let (first, later, long) = LETTERS;
        let still = (first + 2.0 * later + long).max(LINE.0 + LINE.1);
        assert!(first_drawn(0.0) >= still && first_drawn(0.0) < LEAST);
        assert!(first_drawn(3.0) >= 3.0);
    }

    #[test]
    fn a_long_frame_does_not_swallow_it() {
        let mut intro = Intro::default();
        assert!(intro.advance(30.0, true));
        assert!(!intro.is_leaving());
    }
}
