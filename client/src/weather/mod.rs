//! The weather: what each kind of it is ([`Look::numbers`]), and what of it is
//! shown now ([`Control`]). By itself it follows the [`schedule`], which is the same
//! for everybody; a player can choose another for their own screen, or play with
//! single numbers in the weather window. Which weather holds when is decided in
//! `worldclock`, which the server uses as well; only the picture of it is made here.

pub mod front;
pub mod schedule;
pub mod sound;

use engine::{RainQuality, Vec2, Vec3};
use protocol::MapId;
pub use worldclock::weather::State;

use front::{blows_to, Front, Passage};
use schedule::{blended, soaked, Schedule, Sky, Strike, APART};

/// Seconds in which it changes to the weather of another time, for which no front can
/// come.
const JUMP: f64 = 15.0;
/// How much faster the weather can go by.
pub const SPEEDS: [f64; 3] = [1.0, 10.0, 60.0];
/// Where the wind blows to in good weather, as in the engine: X and Z.
const PREVAILING: Vec2 = Vec2::new(1.0, 0.35);
/// The highest sea: from here on the moored boats would come up through the deck
/// of the pier.
pub const HIGHEST_SEA: f32 = 0.72;
/// How far away the buttons of the weather window let lightning strike.
const NEAR: f32 = 550.0;
const FAR: f32 = 2800.0;

/// What a kind of weather looks like.
pub trait Look {
    fn numbers(self) -> Numbers;
}

impl Look for State {
    fn numbers(self) -> Numbers {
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
    /// Everywhere.
    pub light: f32,
    pub bolt: Option<u32>,
    /// How bright the bolt is, and its branches compared with it.
    pub channel: f32,
    pub branches: f32,
}

/// The weather of one frame, for whoever draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub numbers: Numbers,
    pub wetness: f32,
    /// How strong this moment's gust is, from -1 to 1.
    pub gust: f32,
    pub flash: Option<Flash>,
    /// While other weather is on its way over the map.
    pub front: Option<Front>,
}

impl Default for Shown {
    /// As the maps were made; also behind the login screen.
    fn default() -> Self {
        Self {
            numbers: State::Fair.numbers(),
            wetness: 0.0,
            gust: 0.0,
            flash: None,
            front: None,
        }
    }
}

impl Shown {
    /// Where the wind blows to, along X and Z, with length 1.
    pub fn wind_direction(&self) -> Vec2 {
        blows_to(self.numbers.turn)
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
    pub map: MapId,
    /// What its weather is drawn from, see [`Schedule::of`]: the key of the map.
    pub sky: &'a str,
    pub time: f64,
}

/// What a script has fixed, so that its pictures are the same every time.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frozen {
    /// Of the schedule, in seconds.
    pub time: Option<f64>,
    /// A strike and how many seconds ago it was.
    pub strike: Option<(Strike, f64)>,
    /// One weather that takes the place of another, so many seconds after that began.
    pub passage: Option<(State, State, f64)>,
    /// Exactly this, and how wet the ground is: for changes without a front.
    pub blend: Option<(Numbers, f32)>,
}

/// Decides what is shown, and remembers what is on its way.
pub struct Control {
    /// Changes come at once instead of with a front.
    pub instant: bool,
    pub overrides: Overrides,
    /// The weather window is open.
    pub window: bool,
    /// How much faster the weather goes by, as long as that is open.
    pub speed: f64,
    pub frozen: Frozen,
    /// Seconds that the schedule is ahead of everybody else's.
    skipped: f64,
    map: Option<MapId>,
    chosen: Option<Choice>,
    /// The way to the weather that was chosen, and how long ago it began.
    arrival: Option<(Passage, f64)>,
    /// What was shown before a jump in the schedule, and how long ago.
    fade: Option<(Numbers, f64)>,
    shown: Shown,
    /// Strikes that are still seen or heard, on the clock of this computer. Those of the
    /// schedule are added when they begin, so that all follow the same rules.
    struck: Vec<Strike>,
    /// The two clocks at the last frame.
    last: Option<(f64, f64)>,
    /// Those that began to be heard in this frame.
    thunder: Vec<Strike>,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            instant: false,
            overrides: Overrides::default(),
            window: false,
            speed: 1.0,
            frozen: Frozen::default(),
            skipped: 0.0,
            map: None,
            chosen: None,
            arrival: None,
            fade: None,
            shown: Shown::default(),
            struck: Vec::new(),
            last: None,
            thunder: Vec::new(),
        }
    }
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
    pub line: Option<LineReport>,
}

/// Of a front that is on its way.
pub struct LineReport {
    /// Kilometres, and where it is from here.
    pub distance: f32,
    pub direction: Vec2,
    /// Seconds until the clouds are overhead; below 0 since they were.
    pub overhead: f64,
    /// Until the first drops, if it brings rain that was not there.
    pub drops: Option<f64>,
    /// Until all of it is over.
    pub over: f64,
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
        let schedule = Schedule::of(place.sky);
        let fresh = self.last.is_none() || self.map != Some(place.map);
        if fresh {
            self.map = Some(place.map);
            (self.fade, self.arrival) = (None, None);
            self.struck.clear();
            self.last = None;
        }
        let speed = if self.window {
            self.speed.max(1.0)
        } else {
            1.0
        };
        let faster = f64::from(passed) * speed;
        if self.chosen.replace(chosen).is_some_and(|c| c != chosen) && !fresh {
            match chosen {
                Choice::Automatic => self.begin_fade(),
                Choice::Always(state) => {
                    self.fade = None;
                    self.arrival = Some((Passage::new(self.shown.numbers, state), 0.0));
                }
            }
        }
        if self.instant || chosen == Choice::Automatic {
            self.arrival = None;
        }
        if chosen == Choice::Automatic && !fresh {
            self.skipped += faster - f64::from(passed);
        }
        let time = self.frozen.time.unwrap_or(place.time + self.skipped);

        let now = match (self.frozen.passage, &mut self.arrival, chosen) {
            (Some((from, to, since)), ..) => Ok((Passage::new(from.numbers(), to), since)),
            (None, Some((passage, since)), _) => {
                *since += faster;
                Ok((*passage, *since))
            }
            (None, None, Choice::Automatic) => Ok(schedule.passage(time)),
            (None, None, Choice::Always(state)) => Err(state),
        };
        let (mut numbers, mut front) = match &now {
            Ok((passage, since)) => (passage.numbers(*since), passage.front(*since)),
            Err(state) => (state.numbers(), None),
        };
        if self.arrival.is_some_and(|(p, since)| since >= p.seconds()) {
            self.arrival = None;
        }
        if let Some((from, since)) = &mut self.fade {
            *since += f64::from(passed);
            let part = blended(*since, JUMP);
            numbers = lerp(from, &numbers, part);
            if part >= 1.0 {
                self.fade = None;
            }
        }
        if let Some((blend, _)) = self.frozen.blend {
            (numbers, front) = (blend, None);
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
        if overrides.cover.is_some() || overrides.light.is_some() {
            // The whole sky is to look like that.
            front = None;
        }
        let scheduled =
            chosen == Choice::Automatic && self.fade.is_none() && self.frozen.passage.is_none();
        let still = scheduled && overrides == Overrides::default();
        let wetness = match (overrides.wetness, &now) {
            (Some(wetness), _) => wetness,
            (None, Ok((passage, since))) if self.frozen.passage.is_some() => {
                passage.wetness(*since)
            }
            (None, _) if fresh || self.instant => match still {
                true => schedule.wetness(time),
                false => soaked(1.0, numbers.rain, 1e6),
            },
            // After the player's own weather it dries or gets wet as always.
            (None, _) if still => {
                let right = schedule.wetness(time);
                let most = faster as f32 / 60.0;
                right.clamp(self.shown.wetness - most, self.shown.wetness + most)
            }
            (None, _) => soaked(self.shown.wetness, numbers.rain, faster as f32),
        };
        self.shown = Shown {
            numbers,
            wetness: self.frozen.blend.map_or(wetness, |(_, wet)| wet),
            gust: gust(self.frozen.time.unwrap_or(place.time)),
            flash: None,
            front,
        };
        let sky = |at| {
            if still {
                return schedule.sky(at);
            }
            Sky {
                a_minute: numbers.lightning,
                line: front,
            }
        };
        self.strike(&schedule, sky, (time, own_time), speed, flashes);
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
        (self.fade, self.arrival) = (None, None);
        self.skipped = 0.0;
        self.struck.clear();
        self.thunder.clear();
        self.shown = Shown::default();
    }

    fn begin_fade(&mut self) {
        self.fade = (!self.instant).then_some((self.shown.numbers, 0.0));
    }

    /// `now`: the time of the schedule and that of this computer.
    fn strike(
        &mut self,
        schedule: &Schedule,
        sky: impl Fn(f64) -> Sky,
        now: (f64, f64),
        speed: f64,
        flashes: Flashes,
    ) {
        self.thunder.clear();
        let (time, own_time) = now;
        if let Some((last, last_own)) = self.last {
            // Not after a jump: all that was skipped would come at once.
            if (0.0..=speed).contains(&(time - last)) {
                for strike in schedule.strikes(last, time, sky) {
                    let ago = (time - strike.time) / speed;
                    let time = own_time - ago;
                    // However fast the weather goes by, and whatever the player lets
                    // strike: never two at once, nor one right after the other.
                    let alone = |s: &Strike| (s.time - time).abs() >= APART;
                    if strike.time > last && self.struck.iter().all(alone) {
                        self.struck.push(Strike { time, ..strike });
                    }
                }
            }
            if (0.0..1.0).contains(&(own_time - last_own)) {
                let heard = |s: &&Strike| (last_own..own_time).contains(&s.thunder());
                self.thunder.extend(self.struck.iter().filter(heard));
            }
        }
        self.struck
            .retain(|s| s.thunder().max(s.time + APART) + 1.0 > own_time);
        let flash = |strike: &Strike, age: f64| {
            let (light, channel, branches) = match flashes {
                Flashes::Full => (strike.light(age), strike.channel(age), strike.branches(age)),
                Flashes::Soft => {
                    let light = strike.soft_light(age);
                    (light, light, 1.0)
                }
                Flashes::Off => (0.0, 0.0, 0.0),
            };
            let [x, z] = strike.place;
            Flash {
                place: Vec3::new(x, 0.0, z),
                light,
                bolt: strike.has_bolt.then_some(strike.seed),
                channel,
                branches,
            }
        };
        let flashing = match &self.frozen.strike {
            Some((strike, age)) => Some(flash(strike, *age)),
            // They are so far apart that there is at most one.
            None => {
                let ages = self.struck.iter().map(|s| flash(s, own_time - s.time));
                ages.max_by(|a, b| a.light.total_cmp(&b.light))
            }
        };
        self.shown.flash = flashing.filter(|f| f.light > 0.0);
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
        let time = strike.time.max(last + APART);
        if time < strike.time + 5.0 {
            self.struck.push(Strike { time, ..strike });
        }
    }

    /// To the next change of the schedule: the front begins to come.
    pub fn next_front(&mut self, place: Place) {
        let schedule = Schedule::of(place.sky);
        let time = place.time + self.skipped;
        self.begin_fade();
        // A moment later, or rounding could leave it before the change.
        self.skipped += schedule.at(time).1.ends - time + 1.0;
        if self.instant {
            self.skipped += schedule.passage(place.time + self.skipped).0.seconds();
        }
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
        let schedule = Schedule::of(place.sky);
        let time = place.time + self.skipped;
        let (before, front) = schedule.at(time);
        let (from, to, way) = match (chosen, &self.arrival) {
            (Choice::Automatic, _) => (before, front.state, Some(schedule.passage(time))),
            (Choice::Always(state), arrival) => (state, state, *arrival),
        };
        let progress = way.map_or(1.0, |(p, since)| (since / p.seconds()).clamp(0.0, 1.0));
        let line = way.and_then(|(passage, since)| {
            let front = passage.front(since)?;
            let brings = to.numbers().rain > passage.from.rain;
            Some(LineReport {
                distance: front.distance() / 1000.0,
                direction: front.direction(),
                overhead: passage.lead - since,
                drops: brings.then_some(passage.lead + front::FIRST_DROPS - since),
                over: passage.seconds() - since,
            })
        });
        let automatic = chosen == Choice::Automatic;
        let rate = (!automatic).then_some(self.shown.numbers.lightning);
        let rate = self.overrides.lightning.or(rate);
        let next = schedule.next_strike(time, rate);
        let upcoming = schedule.upcoming(time, 5400.0).into_iter();
        Report {
            from,
            to,
            progress: progress as f32,
            next_change: automatic.then_some(front.ends - time),
            next_strike: next.map(|s| s.time - time),
            upcoming: upcoming.map(|f| (f.state, f.begins - time)).collect(),
            skipped: self.skipped(),
            line,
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

    fn at(time: f64) -> Place<'static> {
        Place {
            map: MapId(1),
            sky: TOWN,
            time,
        }
    }

    fn step(control: &mut Control, time: f64, chosen: Choice) -> Shown {
        let place = at(time);
        control.advance(place, chosen, Flashes::Full, time, 0.1)
    }

    #[test]
    fn automatic_weather_is_that_of_the_schedule() {
        let mut control = Control::default();
        let schedule = Schedule::of(TOWN);
        for i in 0..40_000 {
            let time = f64::from(i) * 0.1;
            let shown = step(&mut control, time, Choice::Automatic);
            assert_eq!(shown.numbers, schedule.numbers(time));
            assert!((shown.wetness - schedule.wetness(time)).abs() < 1e-2);
            let (passage, since) = schedule.passage(time);
            assert_eq!(shown.front, passage.front(since));
        }
    }

    /// World time is in seconds since 1970.
    #[test]
    fn nothing_shakes_at_a_time_as_big_as_it_really_is() {
        let mut control = Control::default();
        let mut last: Option<Shown> = None;
        for i in 0..100_000 {
            let time = 1.8e9 + f64::from(i) * 0.05;
            let shown = step(&mut control, time, Choice::Automatic);
            if let Some(last) = last {
                assert!((shown.gust - last.gust).abs() < 0.045, "{i}");
                assert!((shown.numbers.light - last.numbers.light).abs() < 0.002);
                assert!((shown.wetness - last.wetness).abs() < 0.01, "{i}");
            }
            last = Some(shown);
        }
    }

    #[test]
    fn a_choice_comes_with_a_front_or_at_once() {
        let mut control = Control::default();
        let storm = Choice::Always(State::Thunderstorm);
        let first = step(&mut control, 0.0, Choice::Always(State::Clear));
        let mut time = 0.1;
        let next = step(&mut control, time, storm);
        assert_eq!(first.numbers, next.numbers);
        let front = next.front.expect("it begins at once");
        assert!(front.gone < -12_000.0 && first.front.is_none());
        while time < 481.0 {
            time += 0.1;
            step(&mut control, time, storm);
        }
        let there = step(&mut control, time, storm);
        assert_eq!(there.numbers, State::Thunderstorm.numbers());
        assert!(there.wetness > 0.5 && there.front.is_none());
        control.instant = true;
        let clear = step(&mut control, time, Choice::Always(State::Clear));
        assert_eq!(clear.numbers, State::Clear.numbers());
        assert_eq!((clear.wetness, clear.front), (0.0, None));
    }

    #[test]
    fn the_next_front_is_where_the_schedule_changes() {
        let mut control = Control::default();
        let place = Place {
            map: MapId(1),
            sky: TOWN,
            time: 1000.0,
        };
        let before = step(&mut control, 1000.0, Choice::Automatic);
        let next = control.report(place, Choice::Automatic).upcoming[0].0;
        control.next_front(place);
        let after = step(&mut control, 1000.0, Choice::Automatic);
        assert!((before.numbers.light - after.numbers.light).abs() < 0.01);
        let report = control.report(place, Choice::Automatic);
        assert_eq!(report.to, next);
        let line = report.line.expect("it is on its way");
        assert!(line.distance > 12.0 && line.overhead > 100.0);
        control.back_to_schedule();
        control.instant = true;
        control.next_front(place);
        control.back_to_schedule();
        control.fade = None;
        let back = step(&mut control, 1000.0, Choice::Automatic);
        assert_eq!(back.numbers, before.numbers);
    }

    #[test]
    fn time_goes_by_faster_only_while_the_window_is_open() {
        let mut control = Control {
            speed: 60.0,
            ..Control::default()
        };
        let place = |time| at(time);
        let left = |control: &Control, time| {
            let report = control.report(place(time), Choice::Automatic);
            report.next_change.expect("it follows the schedule")
        };
        step(&mut control, 0.0, Choice::Automatic);
        step(&mut control, 0.1, Choice::Automatic);
        assert!(!control.skipped());
        control.window = true;
        let before = left(&control, 0.1);
        step(&mut control, 0.2, Choice::Automatic);
        assert!((before - left(&control, 0.2) - 6.0).abs() < 1e-3);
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
        assert!(heard[1] - heard[0] >= APART - 0.06, "{heard:?}");
    }

    /// Buttons, the schedule and a clock that runs faster together: always one bolt at
    /// a time, the same from beginning to end, and then a pause.
    #[test]
    fn there_is_never_more_than_one_strike() {
        let mut control = Control {
            window: true,
            speed: 60.0,
            ..Control::default()
        };
        control.overrides.lightning = Some(12.0);
        let mut last: Option<(Vec3, f64, f64)> = None;
        let mut strikes = 0;
        for i in 0..40_000 {
            let time = f64::from(i) / 60.0;
            if i % 97 == 0 {
                control.strike_now(time, i % 2 == 0);
            }
            let place = at(time);
            let choice = Choice::Automatic;
            let shown = control.advance(place, choice, Flashes::Full, time, 1.0 / 60.0);
            if let Some(flash) = shown.flash {
                match &mut last {
                    Some((place, _, seen)) if *place == flash.place => *seen = time,
                    _ => {
                        if let Some((_, began, seen)) = last {
                            assert!(time - seen > 1.0 && time - began > APART - 0.05);
                        }
                        strikes += 1;
                        last = Some((flash.place, time, time));
                    }
                }
            }
        }
        assert!(strikes > 100, "{strikes}");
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
