//! The weather window: for watching the weather and playing with it. It opens from
//! the sky window (F4) and the options, and only changes this player's screen.

use engine::egui::{self, Button, RichText, Slider, Ui};
use engine::RainQuality;

use super::{scene_options, theme};
use crate::view::scene_options::SceneOptions;
use crate::weather::{
    Choice, Control, Flashes, LineReport, Overrides, Place, Report, State, RAIN_DETAILS, SPEEDS,
};

const WIDTH: f32 = 470.0;

/// A row of buttons of which one is chosen.
fn row<T: Copy + PartialEq>(ui: &mut Ui, chosen: &mut T, offered: &[(&str, T)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().button_padding.x = 11.0;
        for (name, value) in offered {
            if ui
                .add(Button::new(*name).selected(value == chosen))
                .clicked()
            {
                *chosen = *value;
            }
        }
    });
}

fn choice(ui: &mut Ui, chosen: &mut Choice) {
    let states = State::ALL.map(|state| (state.name(), Choice::Always(state)));
    let mut offered = vec![("Automatic", Choice::Automatic)];
    offered.extend(states);
    row(ui, chosen, &offered);
}

/// The part of the options page. `window`: whether the weather window is open.
pub fn options(ui: &mut Ui, options: &mut SceneOptions) {
    theme::caption(ui, "Weather");
    choice(ui, &mut options.weather);
    theme::note(
        ui,
        "Automatic: the same for everybody on a map. Anything else is only on your screen. \
         Needs Sky. F4 opens the weather window.",
    );
    theme::caption(ui, "Lightning flashes");
    let flashes = [
        ("Full", Flashes::Full),
        ("Soft", Flashes::Soft),
        ("Off", Flashes::Off),
    ];
    row(ui, &mut options.lightning, &flashes);
    theme::note(
        ui,
        "Soft: a faint glow that does not flicker. Off: only thunder.",
    );
    theme::caption(ui, "Rain detail");
    let details = RAIN_DETAILS.map(|(_, name, quality): (_, _, RainQuality)| (name, quality));
    row(ui, &mut options.rain, &details);
    theme::note(
        ui,
        "How many drops and splashes there are. Off: it only gets wet.",
    );
}

/// Minutes and seconds.
fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// `place`: `None` outside the world, where the weather is always fair. `own_time`:
/// the clock of this computer.
pub fn show(
    ctx: &egui::Context,
    control: &mut Control,
    options: &mut SceneOptions,
    place: Option<Place>,
    own_time: f64,
) {
    let mut open = control.window;
    egui::Window::new("Weather")
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        // Beside the sky window.
        .default_pos([570.0, 60.0])
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            let Some(place) = place else {
                ui.label("There is weather only in the world.");
                return;
            };
            theme::note(
                ui,
                "All of this is only on your screen: the others keep seeing the weather of \
                 the schedule. Nothing here is saved, except for what is chosen under Weather \
                 and Time of day.",
            );
            let most = ctx.content_rect().height() - 300.0;
            egui::ScrollArea::vertical()
                .max_height(most)
                .min_scrolled_height(most)
                .show(ui, |ui| {
                    ui.set_width(WIDTH - 14.0);
                    contents(ui, control, options, place, own_time);
                });
        });
    control.window = open;
}

fn contents(
    ui: &mut Ui,
    control: &mut Control,
    options: &mut SceneOptions,
    place: Place,
    own_time: f64,
) {
    readout(ui, &control.report(place, options.weather));

    theme::caption(ui, "Weather");
    choice(ui, &mut options.weather);
    ui.horizontal(|ui| {
        let away = options.weather != Choice::Automatic || control.skipped();
        if ui
            .add_enabled(away, Button::new("Back to automatic"))
            .clicked()
        {
            options.weather = Choice::Automatic;
            control.back_to_schedule();
        }
        if ui.button("Next front").clicked() {
            options.weather = Choice::Automatic;
            control.next_front(place);
        }
    });
    theme::caption(ui, "Changes");
    let kinds = [
        ("With a front, as it really comes", false),
        ("At once", true),
    ];
    row(ui, &mut control.instant, &kinds);
    theme::caption(ui, "Speed of the weather");
    let names = SPEEDS.map(|speed| (format!("x{speed:.0}"), speed));
    let speeds = names
        .each_ref()
        .map(|(name, speed)| (name.as_str(), *speed));
    row(ui, &mut control.speed, &speeds);
    theme::note(
        ui,
        "While this window is open. A front needs 5 to 8 minutes, at x10 about 40 seconds.",
    );

    theme::caption(ui, "Lightning");
    ui.horizontal(|ui| {
        if ui.button("Lightning now").clicked() {
            control.strike_now(own_time, true);
        }
        if ui.button("Lightning far").clicked() {
            control.strike_now(own_time, false);
        }
    });

    theme::caption(ui, "Single numbers, while this window is open");
    let now = *control.shown();
    let numbers = now.numbers;
    let set = &mut control.overrides;
    ui.spacing_mut().slider_width = 250.0;
    egui::Grid::new("weather numbers")
        .num_columns(2)
        .show(ui, |ui| {
            let percent = |value: f32| f64::from(value * 100.0);
            for (name, value, own, range, unit) in [
                ("Clouds", &mut set.cover, numbers.cover, 2.0, " %"),
                ("Daylight", &mut set.light, numbers.light, 1.0, " %"),
                ("Rain", &mut set.rain, numbers.rain, 1.0, " %"),
                ("Wind", &mut set.wind, numbers.wind, 1.0, " %"),
                ("Sight in the fog", &mut set.view, numbers.view, 1.0, " %"),
                ("Wetness", &mut set.wetness, now.wetness, 1.0, " %"),
                (
                    "Sea",
                    &mut set.sea,
                    numbers.sea,
                    crate::weather::HIGHEST_SEA,
                    " %",
                ),
            ] {
                // The lowest that still shows something.
                let least = if name == "Sight in the fog" {
                    15.0
                } else {
                    0.0
                };
                number(ui, name, value, own, 100.0, least..=percent(range), unit);
            }
            number(
                ui,
                "Wind direction",
                &mut set.turn,
                numbers.turn,
                1.0,
                -180.0..=180.0,
                "°",
            );
            let rate = numbers.lightning;
            number(
                ui,
                "Strikes a minute",
                &mut set.lightning,
                rate,
                1.0,
                0.0..=10.0,
                "",
            );
        });
    let any = *set != Overrides::default();
    if ui
        .add_enabled(any, Button::new("Reset all numbers"))
        .clicked()
    {
        *set = Overrides::default();
    }
    theme::note(
        ui,
        "Clouds: 100 % is what the map has by itself. The sea ends where the boats would \
         come up through the pier.",
    );
    scene_options::time(ui, options);
}

/// A slider that follows the weather until somebody moves it.
fn number(
    ui: &mut Ui,
    name: &str,
    value: &mut Option<f32>,
    own: f32,
    factor: f32,
    range: std::ops::RangeInclusive<f64>,
    unit: &str,
) {
    let mut text = RichText::new(name);
    if value.is_some() {
        text = text.strong();
    }
    ui.label(text);
    ui.horizontal(|ui| {
        let before = f64::from(value.unwrap_or(own) * factor).round();
        let mut shown = before;
        ui.add(
            Slider::new(&mut shown, range)
                .fixed_decimals(0)
                .suffix(unit),
        );
        if shown != before {
            *value = Some(shown as f32 / factor);
        }
        if value.is_some() && ui.small_button("reset").clicked() {
            *value = None;
        }
    });
    ui.end_row();
}

/// On a map with north at the top, where Z grows to the south.
fn compass(direction: engine::Vec2) -> &'static str {
    const NAMES: [&str; 8] = [
        "north",
        "north-east",
        "east",
        "south-east",
        "south",
        "south-west",
        "west",
        "north-west",
    ];
    let turn = direction.x.atan2(-direction.y) / std::f32::consts::FRAC_PI_4;
    NAMES[(turn.round() as i32).rem_euclid(8) as usize]
}

fn where_it_is(line: &LineReport) -> String {
    let (distance, side) = (line.distance, compass(line.direction));
    if distance < 1.0 {
        "The front is overhead".to_owned()
    } else if line.overhead > 0.0 {
        format!("The front is {distance:.0} km away in the {side}")
    } else {
        format!("The front has gone on, {distance:.0} km to the {side}")
    }
}

fn what_comes(line: &LineReport) -> String {
    if line.overhead > 0.0 {
        return format!("Its clouds are overhead in {}", clock(line.overhead));
    }
    match line.drops.filter(|seconds| *seconds > 0.0) {
        Some(seconds) => format!("First drops in {}", clock(seconds)),
        None => format!("All of it is over in {}", clock(line.over)),
    }
}

fn readout(ui: &mut Ui, report: &Report) {
    theme::caption(ui, "Now");
    let state = if report.progress < 1.0 {
        let percent = report.progress * 100.0;
        if report.from == report.to {
            format!("Changing to {}, {percent:.0} %", report.to.name())
        } else {
            let (from, to) = (report.from.name(), report.to.name());
            format!("{from} becomes {to}, {percent:.0} %")
        }
    } else {
        report.to.name().to_owned()
    };
    ui.label(RichText::new(state).size(17.0).strong());
    if let Some(line) = &report.line {
        ui.label(where_it_is(line));
        ui.label(what_comes(line));
    }
    ui.label(match report.next_change {
        Some(seconds) => format!("Next change in {}", clock(seconds)),
        None => "Stays like this: chosen by you".to_owned(),
    });
    ui.label(match report.next_strike {
        Some(seconds) if seconds < 60.0 => format!("Next lightning in {seconds:.0} s"),
        Some(seconds) => format!("Next lightning in {}", clock(seconds)),
        None => "No lightning in the next 40 minutes".to_owned(),
    });
    theme::caption(ui, "Schedule");
    if report.skipped {
        theme::note(
            ui,
            "You are ahead of it: what the others see comes earlier here.",
        );
    }
    egui::Grid::new("weather schedule")
        .num_columns(4)
        .spacing([18.0, 2.0])
        .show(ui, |ui| {
            for (i, (state, seconds)) in report.upcoming.iter().enumerate() {
                ui.label(format!("in {}", clock(*seconds)));
                ui.label(state.name());
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_front_is_told_in_words() {
        let mut line = LineReport {
            distance: 12.3,
            direction: engine::Vec2::new(-1.0, -0.3),
            overhead: 125.0,
            drops: Some(139.0),
            over: 365.0,
        };
        assert_eq!(where_it_is(&line), "The front is 12 km away in the west");
        assert_eq!(what_comes(&line), "Its clouds are overhead in 2:05");
        (line.overhead, line.drops) = (-5.0, Some(9.0));
        assert_eq!(what_comes(&line), "First drops in 0:09");
        assert_eq!(compass(engine::Vec2::Y), "south");
    }

    #[test]
    fn times_are_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(59.7), "1:00");
        assert_eq!(clock(605.0), "10:05");
        assert_eq!(clock(-3.0), "0:00");
    }
}
