//! How people who meet keep out of each other's way.
//!
//! A few times a second everybody who walks compares some ways to go on: how far beside
//! their line, and how fast. For each they look some seconds ahead along the lines of
//! those around them, who go on as they last decided. They take the cheapest: straight on
//! if nobody is in the way, else a step to the right for those who come towards them, to
//! the left past those they overtake, or slower. They decide one after the other in a
//! fixed order, so the first makes room and the next sees it.
//!
//! That is only to look sensible. What keeps them apart is [`may_go`]: nobody takes a
//! step that brings them closer to another than [`GAP`].

use super::track::{distance, from_leg, Track};

type Point = [f32; 2];

/// Two who walk are never closer than this, from middle to middle.
pub(super) const GAP: f32 = 0.5;
/// What they try to keep.
const WANTED: f32 = 0.65;
/// Those who come towards each other both go this far to the right.
const KEEP_RIGHT: f32 = 0.33;
/// Metres beside the line that they try.
const ASIDE: [f32; 5] = [0.0, KEEP_RIGHT, 0.5, 0.65, 0.85];
/// Shares of their speed that they try.
const PACES: [f32; 3] = [1.0, 0.5, 0.0];
/// They look ahead in steps of this many seconds.
const STEP: f32 = 0.25;
const STEPS: usize = 16;
/// As far ahead there must be ground beside the line.
const STEPS_ON_GROUND: usize = 7;
/// Nobody farther than this is met within that time.
const NEAR: f32 = 2.0 * 1.7 * STEP * STEPS as f32 + 1.0;
/// So near they come to those who stand in the way after being held up for so many
/// seconds: first shoulder to shoulder, then closer.
const SQUEEZE: f32 = 0.38;
const SQUEEZES: f32 = 3.0;
const SQUEEZE_HARD: f32 = 0.25;
const SQUEEZES_HARD: f32 = 6.0;
/// After this many seconds they walk through whoever is in the way.
pub(super) const PUSHES: f32 = 15.0;
/// They stay like that until they have walked for this many seconds.
const CALMS_DOWN: f32 = 2.0;

/// What somebody does about others in the way.
#[derive(Debug, Clone, Copy, Default, PartialEq, PartialOrd)]
pub(super) enum Mood {
    #[default]
    Patient,
    /// No longer keeps the distance to those who stand there.
    Squeezes,
    SqueezesHard,
    /// Walks through whoever is in the way. The last resort, so that nobody is ever stuck
    /// for good.
    Pushes,
}

impl Mood {
    /// After being held up for so many seconds, less those walked since.
    pub fn after(self, held_up: f32) -> Self {
        let steps = [
            (Self::Pushes, PUSHES),
            (Self::SqueezesHard, SQUEEZES_HARD),
            (Self::Squeezes, SQUEEZES),
        ];
        let reached = steps.into_iter().find(|(mood, after)| {
            let calm = if self >= *mood { CALMS_DOWN } else { 0.0 };
            held_up >= after - calm
        });
        reached.map_or(Self::Patient, |(mood, _)| mood)
    }

    /// How near one goes to somebody who stands there, if this is possible at all with
    /// where one is going.
    fn gap(self, usual: f32) -> f32 {
        match self {
            Self::Patient => usual,
            Self::Squeezes => usual.min(SQUEEZE),
            Self::SqueezesHard => usual.min(SQUEEZE_HARD),
            Self::Pushes => 0.0,
        }
    }
}

/// How somebody means to go on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Plan {
    /// Metres to the right of the line.
    pub aside: f32,
    /// Share of the walking speed.
    pub pace: f32,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            aside: 0.0,
            pace: 1.0,
        }
    }
}

/// Somebody in the world.
pub(super) struct Walker<'a> {
    pub position: Point,
    pub line: &'a [Point],
    pub track: Track,
    /// Metres per second; 0 for those who stand.
    pub speed: f32,
    /// So near to the end of the line they do not go on along it: somebody is there.
    pub stops_at: f32,
    /// Is gone at the end of the line.
    pub leaves: bool,
    pub mood: Mood,
    pub plan: Plan,
}

/// Where somebody will be, every [`STEP`] seconds; infinitely far once they have left.
type Path = [Point; STEPS + 1];

impl Walker<'_> {
    fn stands(&self) -> bool {
        self.speed == 0.0
    }

    fn path(&self, plan: Plan) -> Path {
        let mut path = [self.position; STEPS + 1];
        if self.stands() {
            return path;
        }
        let mut track = self.track;
        let end = self.line.last().copied().unwrap_or(self.position);
        let mut last = self.position;
        for place in path.iter_mut().skip(1) {
            if distance(last, end) < self.stops_at {
                *place = last;
                continue;
            }
            let metres = self.speed * plan.pace * STEP;
            track.go(self.line, metres, plan.aside, STEP);
            *place = if self.leaves && track.is_at_end(self.line) {
                [f32::INFINITY; 2]
            } else {
                track.body(self.line)
            };
            last = *place;
        }
        path
    }
}

/// How bad it is to go one way while somebody else goes another: 0 if they stay `wanted`
/// apart, more the closer and the sooner they meet.
fn conflict(mine: &Path, theirs: &Path, wanted: f32) -> f32 {
    let between = |i: usize| -> Option<Point> {
        let (a, b) = (mine.get(i)?, theirs.get(i)?);
        let way = [b[0] - a[0], b[1] - a[1]];
        way.iter().all(|v| v.is_finite()).then_some(way)
    };
    let mut worst = 0f32;
    for i in 0..STEPS {
        let (Some(from), Some(to)) = (between(i), between(i + 1)) else {
            break;
        };
        let far = from_leg([0.0; 2], from, to);
        if far < wanted {
            let sooner = 1.5 - i as f32 / STEPS as f32;
            worst = worst.max((1.0 + 2.0 * (wanted - far) / wanted) * sooner);
        }
    }
    worst
}

/// Lets everybody decide how to go on. `None`: not in the world. `is_ground`: whether one
/// can stand there with dry feet; the lines themselves are always ground.
pub(super) fn decide(walkers: &mut [Option<Walker>], is_ground: impl Fn(Point) -> bool) {
    let mut paths: Vec<Option<Path>> = Vec::with_capacity(walkers.len());
    for one in walkers.iter() {
        paths.push(one.as_ref().map(|one| one.path(one.plan)));
    }
    let near = |walkers: &[Option<Walker>], index: usize| -> Vec<usize> {
        let position = |i: usize| walkers.get(i)?.as_ref().map(|w| w.position);
        let Some(here) = position(index) else {
            return Vec::new();
        };
        let others = (0..walkers.len()).filter(|i| *i != index);
        others
            .filter(|i| position(*i).is_some_and(|p| distance(p, here) < NEAR))
            .collect()
    };
    // Those who come towards each other both keep to the right, whoever decides first.
    let mut preferred = vec![0f32; walkers.len()];
    for index in 0..walkers.len() {
        for other in near(walkers, index) {
            if let (Some(Some(one)), Some(Some(them)), Some(prefers)) = (
                walkers.get(index),
                walkers.get(other),
                preferred.get_mut(index),
            ) {
                if !one.stands() && !them.stands() && come_towards(one, them) {
                    *prefers = KEEP_RIGHT;
                }
            }
        }
    }
    for ((one, path), prefers) in walkers.iter_mut().zip(&mut paths).zip(&preferred) {
        if let Some(one) = one.as_mut().filter(|_| *prefers > 0.0) {
            let plan = Plan {
                aside: *prefers,
                ..one.plan
            };
            if one.plan.aside.abs() < *prefers && is_possible(one, plan, &is_ground) {
                one.plan = plan;
                *path = Some(one.path(plan));
            }
        }
    }
    for index in 0..walkers.len() {
        let around = near(walkers, index);
        let prefers = preferred.get(index).copied().unwrap_or_default();
        let Some(Some(one)) = walkers.get(index) else {
            continue;
        };
        if one.stands() {
            continue;
        }
        let others: Vec<(&Walker, &Path)> = around
            .iter()
            .filter_map(|i| Some((walkers.get(*i)?.as_ref()?, paths.get(*i)?.as_ref()?)))
            .collect();
        let plan = if one.mood == Mood::Pushes {
            Plan::default()
        } else {
            best(one, &others, prefers, &is_ground)
        };
        let path = one.path(plan);
        if let (Some(Some(one)), Some(known)) = (walkers.get_mut(index), paths.get_mut(index)) {
            one.plan = plan;
            *known = Some(path);
        }
    }
}

/// Whether two on their way go against each other and are about to pass.
fn come_towards(one: &Walker, them: &Walker) -> bool {
    let (mine, theirs) = (
        one.track.direction(one.line),
        them.track.direction(them.line),
    );
    if mine[0] * theirs[0] + mine[1] * theirs[1] > -0.5 {
        return false;
    }
    // Both on their lines.
    let plan = Plan::default();
    conflict(&one.path(plan), &them.path(plan), 0.9) > 0.0
}

/// Whether there is ground all the way for as long as it takes to be back on the line.
fn is_possible(one: &Walker, plan: Plan, is_ground: impl Fn(Point) -> bool) -> bool {
    if plan.aside == 0.0 {
        return true;
    }
    let path = one.path(plan);
    let soon = path.iter().skip(1).take(STEPS_ON_GROUND);
    soon.filter(|p| p[0].is_finite()).all(|p| is_ground(*p))
}

fn best(
    one: &Walker,
    others: &[(&Walker, &Path)],
    prefers: f32,
    is_ground: impl Fn(Point) -> bool,
) -> Plan {
    let end = one.line.last().copied().unwrap_or(one.position);
    // Nobody can keep farther from others than they are now, or than those stand who are
    // at the place where they are going.
    let wanted = |them: &Walker| {
        let mut wanted = WANTED.min(distance(one.position, them.position));
        if them.stands() {
            wanted = one.mood.gap(wanted.min(distance(end, them.position)));
        }
        wanted - 0.02
    };
    let conflicts = |path: &Path| -> f32 {
        let each = others.iter().map(|(w, p)| conflict(path, p, wanted(w)));
        each.sum()
    };
    let simple = Plan {
        aside: prefers,
        pace: 1.0,
    };
    let straight_on = one.path(simple);
    if conflicts(&straight_on) == 0.0 && is_possible(one, simple, &is_ground) {
        return simple;
    }
    // One passes others who go the same way on the left.
    let mine = one.track.direction(one.line);
    let overtakes = others.iter().any(|(them, path)| {
        let theirs = them.track.direction(them.line);
        !them.stands()
            && mine[0] * theirs[0] + mine[1] * theirs[1] > 0.5
            && conflict(&straight_on, path, wanted(them)) > 0.0
    });
    let worse_side = if overtakes { 1.0 } else { -1.0 };

    let mut best = (f32::INFINITY, Plan::default());
    let sides = ASIDE.iter().flat_map(|a| [*a, -*a]);
    for aside in sides.chain([one.plan.aside]) {
        for pace in PACES {
            let plan = Plan { aside, pace };
            let mut cost = (aside - prefers).abs()
                + (aside - one.plan.aside).abs() * 0.3
                + (1.0 - pace) * 1.5
                + (pace - one.plan.pace).abs() * 0.3;
            if aside * worse_side > 0.0 {
                cost += 0.4;
            }
            if cost >= best.0 {
                continue;
            }
            cost += conflicts(&one.path(plan)) * 6.0;
            if cost < best.0 && is_possible(one, plan, &is_ground) {
                best = (cost, plan);
            }
        }
    }
    best.1
}

/// Whether a step from one place to another is allowed: not closer to anybody than they
/// may be, or away from them. `others`: where they are, and whether they stand.
pub(super) fn may_go(
    from: Point,
    to: Point,
    mood: Mood,
    end: Point,
    others: impl IntoIterator<Item = (Point, bool)>,
) -> bool {
    if mood == Mood::Pushes {
        return true;
    }
    others.into_iter().all(|(them, stands)| {
        let gap = if stands {
            mood.gap(GAP.min(distance(end, them) - 0.01))
        } else {
            GAP
        };
        let far = distance(to, them);
        far >= gap || far >= distance(from, them)
    })
}
