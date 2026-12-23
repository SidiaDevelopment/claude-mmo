//! The weather: what each kind of it is ([`State::numbers`]), and what of it is
//! shown now ([`Control`]). By itself it follows the [`schedule`], which is the same
//! for everybody; a player can choose another for their own screen, or play with
//! single numbers in the weather window. The server knows nothing about it.

pub mod schedule;
pub mod sound;

use engine::{RainQuality, Vec2, Vec3};

use schedule::{blended, soaked, Schedule, Strike, FLASH};

/// Seconds in which one weather becomes another.
pub const BLEND: f64 = 75.0;
/// Where the wind blows to in good weather, as in the engine: X and Z.
const PREVAILING: Vec2 = Vec2::new(1.0, 0.35);
/// The highest sea: from here on the moored boats would come up through the deck
/// of the pier.
pub const HIGHEST_SEA: f32 = 0.72;
/// How far away the buttons of the weather window let lightning strike.
const NEAR: f32 = 550.0;
const FAR: f32 = 2800.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Clear,
    Fair,
    Overcast,
    Mist,
    Rain,
    HeavyRain,
    Thunderstorm,
}

impl State {
    pub const ALL: [Self; 7] = [
        Self::Clear,
        Self::Fair,
        Self::Overcast,
        Self::Mist,
        Self::Rain,
        Self::HeavyRain,
        Self::Thunderstorm,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::Fair => "Fair",
            Self::Overcast => "Overcast",
            Self::Mist => "Mist",
            Self::Rain => "Rain",
            Self::HeavyRain => "Heavy rain",
            Self::Thunderstorm => "Thunderstorm",
        }
    }

    pub fn numbers(self) -> Numbers {
        // The weather that the maps were made in.
        let fair = Numbers {
            cover: 1.0,
            sun: 1.0,
            light: 1.0,
            gloom: 0.0,
            view: 1.0,
            wind: 0.0,
            turn: 0.0,
            rain: 0.0,
            sea: 0.35,
            lightning: 0.0,
        };
        match self {
            Self::Fair => fair,
            Self::Clear => Numbers {
                cover: 0.3,
                sea: 0.3,
                ..fair
            },
            Self::Overcast => Numbers {
                cover: 1.85,
                sun: 0.25,
                light: 0.72,
                gloom: 0.25,
                view: 0.9,
                wind: 0.12,
                turn: 12.0,
                sea: 0.42,
                ..fair
            },
            Self::Mist => Numbers {
                cover: 1.5,
                sun: 0.3,
                light: 0.8,
                gloom: 0.2,
                view: 0.45,
                sea: 0.25,
                ..fair
            },
            Self::Rain => Numbers {
                cover: 1.92,
                sun: 0.10,
                light: 0.56,
                gloom: 0.4,
                view: 0.78,
                wind: 0.2,
                turn: 18.0,
                rain: 0.35,
                sea: 0.48,
                ..fair
            },
            Self::HeavyRain => Numbers {
                cover: 2.0,
                sun: 0.0,
                light: 0.38,
                gloom: 0.6,
                view: 0.6,
                wind: 0.34,
                turn: 24.0,
                rain: 0.8,
                sea: 0.6,
                ..fair
            },
            Self::Thunderstorm => Numbers {
                cover: 2.0,
                sun: 0.0,
                light: 0.22,
                gloom: 0.9,
                view: 0.66,
                wind: 0.55,
                turn: 30.0,
                rain: 1.0,
                sea: HIGHEST_SEA,
                lightning: 6.0,
            },
        }
    }
}

/// All that a kind of weather is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Numbers {
    /// Clouds: 0 none, 1 what the map has by itself, 2 a closed layer.
    pub cover: f32,
    /// Factor on the direct light of sun and moon.
    pub sun: f32,
    /// Factor on the light of the sky, also at night.
    pub light: f32,
    /// How grey and blue dark tones are, and how far lanterns are lit by day.
    pub gloom: f32,
    /// Factor on how far one sees.
    pub view: f32,
    /// Wind besides that of the map, as in the open; 0 to 1.
    pub wind: f32,
    /// How many degrees it has turned from the prevailing one.
    pub turn: f32,
    pub rain: f32,
    /// As in the engine's water.
    pub sea: f32,
    /// Strikes in a minute.
    pub lightning: f32,
}

impl Numbers {
    pub fn all(&self) -> [f32; 10] {
        let n = self;
        [
            n.cover,
            n.sun,
            n.light,
            n.gloom,
            n.view,
            n.wind,
            n.turn,
            n.rain,
            n.sea,
            n.lightning,
        ]
    }
}

pub fn lerp(a: &Numbers, b: &Numbers, part: f32) -> Numbers {
    // Exactly the same at both ends: the sky is only calculated for changes.
    if part <= 0.0 {
        return *a;
    }
    if part >= 1.0 {
        return *b;
    }
    let [cover, sun, light, gloom, view, wind, turn, rain, sea, lightning] = {
        let (a, b) = (a.all(), b.all());
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
    };
    Numbers {
        cover,
        sun,
        light,
        gloom,
        view,
        wind,
        turn,
        rain,
        sea,
        lightning,
    }
}

/// What the player has chosen in the options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Choice {
    /// What everybody has.
    #[default]
    Automatic,
    Always(State),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Flashes {
    #[default]
    Full,
    /// One faint glow instead of flickering.
    Soft,
    /// Only thunder.
    Off,
}

/// Single numbers that are set in the weather window. Only while it is open.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Overrides {
    pub cover: Option<f32>,
    pub light: Option<f32>,
    pub rain: Option<f32>,
    pub wind: Option<f32>,
    pub turn: Option<f32>,
    pub view: Option<f32>,
    pub wetness: Option<f32>,
    pub sea: Option<f32>,
    pub lightning: Option<f32>,
}

impl Overrides {
    fn apply(&self, numbers: &mut Numbers) {
        for (value, own) in [
            (self.cover, &mut numbers.cover),
            (self.rain, &mut numbers.rain),
            (self.wind, &mut numbers.wind),
            (self.turn, &mut numbers.turn),
            (self.view, &mut numbers.view),
            (self.sea, &mut numbers.sea),
            (self.lightning, &mut numbers.lightning),
        ] {
            *own = value.unwrap_or(*own);
        }
        if let Some(light) = self.light {
            // The three that make it dark belong together.
            numbers.light = light;
            numbers.gloom = (1.08 * (1.0 - light)).clamp(0.0, 1.0);
            numbers.sun = ((light - 0.55) / 0.45).clamp(0.0, 1.0);
        }
    }
}

/// A flash as it is at this moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flash {
    /// On the ground.
    pub place: Vec3,
    pub light: f32,
    pub bolt: Option<u32>,
}

/// The weather of one frame, for whoever draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub numbers: Numbers,
    pub wetness: f32,
    /// How strong this moment's gust is, from -1 to 1.
    pub gust: f32,
    pub flash: Option<Flash>,
}

impl Default for Shown {
    /// As the maps were made; also behind the login screen.
    fn default() -> Self {
        Self {
            numbers: State::Fair.numbers(),
            wetness: 0.0,
            gust: 0.0,
            flash: None,
        }
    }
}

impl Shown {
    /// Where the wind blows to, along X and Z, with length 1.
    pub fn wind_direction(&self) -> Vec2 {
        let turn = Vec2::from_angle(self.numbers.turn.to_radians());
        turn.rotate(PREVAILING).normalize()
    }

    /// Of the wind in the plants, on a map with this much of it by itself.
    pub fn wind_strength(&self, own: f32) -> f32 {
        // Walls and houses keep off as much of a storm as of a breeze.
        let open = (own / 0.38).clamp(0.4, 1.0);
        let more = self.numbers.wind * open;
        (own + more + more * 0.35 * self.gust).clamp(0.0, 1.0)
    }
}

/// How far lanterns are lit by day, because it is so dark.
pub fn lamps_at(gloom: f32) -> f32 {
    let part = ((gloom - 0.3) / 0.45).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// Gusts follow from the time as well. Slower than those of the engine, which run
/// through the grass: these come and go everywhere.
fn gust(time: f64) -> f32 {
    let wave = |seconds: f64, begin: f64| {
        ((time / seconds + begin).fract() * std::f64::consts::TAU).sin() as f32
    };
    0.5 * wave(11.3, 0.0) + 0.3 * wave(7.1, 0.3) + 0.2 * wave(4.7, 0.6)
}

/// A map and a time on the clock of its server.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub map: &'a str,
    pub time: f64,
}

/// What a script has fixed, so that its pictures are the same every time.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frozen {
    /// Of the schedule, in seconds.
    pub time: Option<f64>,
    /// A strike and how many seconds ago it was.
    pub strike: Option<(Strike, f64)>,
}

/// Decides what is shown, and remembers what is on its way.
#[derive(Default)]
pub struct Control {
    /// Changes come at once instead of within a minute.
    pub instant: bool,
    pub overrides: Overrides,
    /// The weather window is open.
    pub window: bool,
    pub frozen: Frozen,
    /// Seconds that the schedule is ahead of everybody else's.
    skipped: f64,
    map: String,
    chosen: Option<Choice>,
    /// What was shown when something else was chosen, and how long ago.
    fade: Option<(Numbers, f64)>,
    shown: Shown,
    /// Struck by a button or a script: when, on the clock of this computer.
    struck: Vec<Strike>,
    /// The two clocks at the last frame.
    last: Option<(f64, f64)>,
    /// Those that began to be heard in this frame.
    thunder: Vec<Strike>,
}

/// For the weather window.
pub struct Report {
    pub from: State,
    pub to: State,
    /// From one to the other, 0 to 1.
    pub progress: f32,
    /// Seconds. `None`: somebody has chosen the weather, and it stays.
    pub next_change: Option<f64>,
    pub next_strike: Option<f64>,
    pub upcoming: Vec<(State, f64)>,
    pub skipped: bool,
}

impl Control {
    /// Call every frame in the world. `own_time`: the clock of this computer,
    /// `passed`: seconds since the last frame.
    pub fn advance(
        &mut self,
        place: Place,
        chosen: Choice,
        flashes: Flashes,
        own_time: f64,
        passed: f32,
    ) -> Shown {
        let schedule = Schedule::of(place.map);
        let fresh = self.last.is_none() || self.map != place.map;
        if fresh {
            place.map.clone_into(&mut self.map);
            self.fade = None;
            self.struck.clear();
            self.last = None;
        }
        let changed = self.chosen.replace(chosen).is_some_and(|c| c != chosen);
        if changed && !fresh {
            self.begin_fade();
        }
        let time = self.frozen.time.unwrap_or(place.time + self.skipped);
        let mut numbers = match chosen {
            Choice::Automatic => schedule.numbers(time),
            Choice::Always(state) => state.numbers(),
        };
        if let Some((from, since)) = &mut self.fade {
            *since += f64::from(passed);
            let part = blended(*since, BLEND);
            numbers = lerp(from, &numbers, part);
            if part >= 1.0 {
                self.fade = None;
            }
        }
        // Before the overrides: they are not to be blended from.
        let plain = numbers;
        let overrides = if self.window {
            self.overrides
        } else {
            Overrides::default()
        };
        overrides.apply(&mut numbers);
        numbers.sea = numbers.sea.min(HIGHEST_SEA);
        let scheduled = chosen == Choice::Automatic && self.fade.is_none();
        let still = scheduled && overrides == Overrides::default();
        let wetness = match overrides.wetness {
            Some(wetness) => wetness,
            None if fresh || self.instant => match still {
                true => schedule.wetness(time),
                false => soaked(1.0, numbers.rain, 1e6),
            },
            // After the player's own weather it dries or gets wet as always.
            None if still => {
                let right = schedule.wetness(time);
                let most = passed / 60.0;
                right.clamp(self.shown.wetness - most, self.shown.wetness + most)
            }
            None => soaked(self.shown.wetness, numbers.rain, passed),
        };
        self.shown = Shown {
            numbers,
            wetness,
            gust: gust(time),
            flash: None,
        };
        self.strike(&schedule, time, own_time, flashes, still);
        self.last = Some((time, own_time));
        let shown = self.shown;
        // A choice blends from here.
        self.shown.numbers = plain;
        shown
    }

    /// Call every frame outside the world.
    pub fn leave(&mut self) {
        self.last = None;
        self.chosen = None;
        self.fade = None;
        self.skipped = 0.0;
        self.struck.clear();
        self.thunder.clear();
        self.shown = Shown::default();
    }

    fn begin_fade(&mut self) {
        self.fade = (!self.instant).then_some((self.shown.numbers, 0.0));
    }

    fn strike(
        &mut self,
        schedule: &Schedule,
        time: f64,
        own_time: f64,
        flashes: Flashes,
        still: bool,
    ) {
        self.thunder.clear();
        let far = f64::from(FAR + 1000.0) * 0.003;
        let rate = (!still).then_some(self.shown.numbers.lightning);
        let mut now: Vec<(Strike, f64)> = Vec::new();
        if self.shown.numbers.lightning > 0.0 || still {
            let strikes = schedule.strikes(time - far - FLASH, time, rate);
            now.extend(strikes.into_iter().map(|s| (s, time)));
        }
        let scheduled = now.len();
        now.extend(self.struck.iter().map(|s| (*s, own_time)));
        if let Some((last, last_own)) = self.last {
            // Not after a jump: the thunder of all that was skipped at once.
            let heard = |(strike, clock): &&(Strike, f64)| {
                let before = if *clock == time { last } else { last_own };
                let since = clock - before;
                (0.0..1.0).contains(&since) && (before..*clock).contains(&strike.thunder())
            };
            self.thunder
                .extend(now.iter().filter(heard).map(|(s, _)| *s));
        }
        self.struck.retain(|s| s.thunder() + 1.0 > own_time);
        let flash = |strike: &Strike, age: f64| {
            let light = match flashes {
                Flashes::Full => strike.light(age),
                Flashes::Soft => strike.soft_light(age),
                Flashes::Off => 0.0,
            };
            let [x, z] = strike.place;
            Flash {
                place: Vec3::new(x, 0.0, z),
                light,
                bolt: strike.has_bolt.then_some(strike.seed),
            }
        };
        let flashing = match &self.frozen.strike {
            Some((strike, age)) => vec![flash(strike, *age)],
            None => {
                // While time stands still, so does what follows from it.
                let from = self.frozen.time.map_or(0, |_| scheduled);
                let now = now[from..].iter();
                now.map(|(s, clock)| flash(s, clock - s.time)).collect()
            }
        };
        let brightest = flashing.into_iter().filter(|f| f.light > 0.0);
        self.shown.flash = brightest.max_by(|a, b| a.light.total_cmp(&b.light));
    }

    /// Lightning on this screen only. `own_time`: the clock of this computer.
    pub fn strike_now(&mut self, own_time: f64, near: bool) {
        let seed = (own_time * 1000.0) as u32;
        let seed = seed.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
        let distance = if near { NEAR } else { FAR };
        self.strike_at(Strike::at(own_time, distance, (seed % 360) as f32, seed));
    }

    pub fn strike_at(&mut self, strike: Strike) {
        // Nobody can make it flicker faster by clicking.
        let last = self.struck.iter().map(|s| s.time).fold(f64::MIN, f64::max);
        let time = strike.time.max(last + FLASH);
        if time < strike.time + 5.0 {
            self.struck.push(Strike { time, ..strike });
        }
    }

    /// To the next change of the schedule.
    pub fn next_front(&mut self, place: Place) {
        let schedule = Schedule::of(place.map);
        let time = place.time + self.skipped;
        self.begin_fade();
        self.skipped += schedule.at(time).1.ends - time;
        if self.instant {
            self.skipped += BLEND;
        }
        // It blends by itself from what was before.
        self.fade = None;
    }

    pub fn back_to_schedule(&mut self) {
        if self.skipped != 0.0 {
            self.skipped = 0.0;
            self.begin_fade();
        }
    }

    /// The schedule is not where everybody else's is.
    pub fn skipped(&self) -> bool {
        self.skipped != 0.0
    }

    pub fn thunder(&self) -> &[Strike] {
        &self.thunder
    }

    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    pub fn report(&self, place: Place, chosen: Choice) -> Report {
        let schedule = Schedule::of(place.map);
        let time = place.time + self.skipped;
        let (before, front) = schedule.at(time);
        let progress = f64::from(blended(time - front.begins, BLEND));
        let fading = self.fade.map(|(_, since)| blended(since, BLEND));
        let (from, to, progress) = match chosen {
            Choice::Automatic => (before, front.state, fading.unwrap_or(progress as f32)),
            Choice::Always(state) => (state, state, fading.unwrap_or(1.0)),
        };
        let automatic = chosen == Choice::Automatic;
        let rate = (!automatic).then(|| to.numbers().lightning);
        let rate = self.overrides.lightning.or(rate);
        let next = schedule.next_strike(time, rate);
        let upcoming = schedule.upcoming(time, 4500.0).into_iter();
        Report {
            from,
            to,
            progress,
            next_change: automatic.then_some(front.ends - time),
            next_strike: next.map(|s| s.time - time),
            upcoming: upcoming.map(|f| (f.state, f.begins - time)).collect(),
            skipped: self.skipped(),
        }
    }
}

/// In the file and in scripts, on the options page, and what it is.
pub const RAIN_DETAILS: [(&str, &str, RainQuality); 4] = [
    ("off", "Off", RainQuality::Off),
    ("low", "Low", RainQuality::Low),
    ("medium", "Medium", RainQuality::Medium),
    ("high", "High", RainQuality::High),
];

#[cfg(test)]
mod tests {
    use super::*;

    const TOWN: &str = "town";

    fn step(control: &mut Control, time: f64, chosen: Choice) -> Shown {
        let place = Place { map: TOWN, time };
        control.advance(place, chosen, Flashes::Full, time, 0.1)
    }

    #[test]
    fn automatic_weather_is_that_of_the_schedule() {
        let mut control = Control::default();
        let schedule = Schedule::of(TOWN);
        for i in 0..20_000 {
            let time = f64::from(i) * 0.1;
            let shown = step(&mut control, time, Choice::Automatic);
            assert_eq!(shown.numbers, schedule.numbers(time));
            assert!((shown.wetness - schedule.wetness(time)).abs() < 1e-3);
        }
    }

    #[test]
    fn a_choice_comes_slowly_or_at_once_and_goes_again() {
        let mut control = Control::default();
        let storm = Choice::Always(State::Thunderstorm);
        let first = step(&mut control, 0.0, Choice::Always(State::Clear));
        let next = step(&mut control, 0.1, storm);
        assert!((first.numbers.light - next.numbers.light).abs() < 0.01);
        let mut time = 0.1;
        while time < BLEND + 1.0 {
            time += 0.1;
            step(&mut control, time, storm);
        }
        let there = step(&mut control, time, storm);
        assert_eq!(there.numbers, State::Thunderstorm.numbers());
        assert!(there.wetness > 0.5);
        control.instant = true;
        let clear = step(&mut control, time, Choice::Always(State::Clear));
        assert_eq!(clear.numbers, State::Clear.numbers());
        assert_eq!(clear.wetness, 0.0);
    }

    #[test]
    fn the_next_front_is_where_the_schedule_changes() {
        let mut control = Control::default();
        let place = Place {
            map: TOWN,
            time: 1000.0,
        };
        let before = step(&mut control, 1000.0, Choice::Automatic);
        let next = control.report(place, Choice::Automatic).upcoming[0].0;
        control.next_front(place);
        let after = step(&mut control, 1000.0, Choice::Automatic);
        assert!((before.numbers.light - after.numbers.light).abs() < 0.01);
        assert_eq!(control.report(place, Choice::Automatic).to, next);
        control.instant = true;
        control.next_front(place);
        control.back_to_schedule();
        let back = step(&mut control, 1000.0, Choice::Automatic);
        assert_eq!(back.numbers, before.numbers);
    }

    #[test]
    fn sliders_count_only_while_the_window_is_open() {
        let mut control = Control {
            window: true,
            ..Control::default()
        };
        control.overrides.rain = Some(0.7);
        control.overrides.sea = Some(1.0);
        control.overrides.light = Some(0.2);
        let fair = Choice::Always(State::Fair);
        let shown = step(&mut control, 0.0, fair).numbers;
        assert_eq!((shown.rain, shown.sea, shown.sun), (0.7, HIGHEST_SEA, 0.0));
        control.window = false;
        let shown = step(&mut control, 0.1, fair).numbers;
        assert_eq!(shown, State::Fair.numbers());
    }

    #[test]
    fn thunder_follows_each_strike_once() {
        let mut control = Control::default();
        let clear = Choice::Always(State::Clear);
        step(&mut control, 100.0, clear);
        control.strike_now(100.0, true);
        control.strike_now(100.0, true);
        let (mut heard, mut lit) = (Vec::new(), 0);
        for i in 1..200 {
            let time = 100.0 + f64::from(i) * 0.05;
            lit += u32::from(step(&mut control, time, clear).flash.is_some());
            heard.extend(control.thunder().iter().map(|_| time));
        }
        assert!(lit > 20);
        assert_eq!(heard.len(), 2, "{heard:?}");
        assert!((heard[0] - 101.65).abs() < 0.1, "{heard:?}");
        assert!(heard[1] - heard[0] >= FLASH - 0.06, "{heard:?}");
    }

    #[test]
    fn storms_have_lightning_also_when_chosen() {
        let mut control = Control::default();
        let storm = Choice::Always(State::Thunderstorm);
        let mut heard = 0;
        for i in 0..3000 {
            step(&mut control, f64::from(i) * 0.1, storm);
            heard += control.thunder().len();
        }
        assert!((10..60).contains(&heard), "{heard} in five minutes");
        control.leave();
        assert!(control.thunder().is_empty());
    }

    #[test]
    fn fair_weather_changes_nothing() {
        let shown = Shown::default();
        let n = shown.numbers;
        assert_eq!((n.cover, n.sun, n.light, n.view), (1.0, 1.0, 1.0, 1.0));
        assert_eq!(shown.wind_strength(0.16), 0.16);
        assert!(shown.wind_direction().distance(PREVAILING.normalize()) < 1e-6);
        assert_eq!(lamps_at(n.gloom), 0.0);
        assert!(lamps_at(State::Thunderstorm.numbers().gloom) > 0.99);
        let strong = Shown {
            numbers: State::Thunderstorm.numbers(),
            gust: 1.0,
            ..shown
        };
        assert!(strong.wind_strength(0.38) > 0.9 && strong.wind_strength(0.16) < 0.6);
    }
}
