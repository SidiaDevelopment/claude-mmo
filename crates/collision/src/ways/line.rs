//! From a way over cells to one that somebody would walk.

use std::f64::consts::{PI, TAU};

use super::field::Field;

type Place = [f64; 2];

/// Metres that one goes farther to save a turn of one radian (squared).
const TURN: f64 = 0.5;
/// Metres that every corner costs.
const CORNER: f64 = 0.25;
/// Metres before a corner where its arc begins, if there is room.
const ARC: f64 = 3.0;
/// Turn from one piece of an arc to the next, at most, and what is too little for one.
const SHARP: f64 = 14.0 * PI / 180.0;
const SLIGHT: f64 = 5.0 * PI / 180.0;
/// Length of a piece of an arc, about.
const PIECE: f64 = 0.4;
/// How often all corners are moved at most.
const ROUNDS: usize = 60;

pub fn distance(a: Place, b: Place) -> f64 {
    let [x, z] = [0, 1].map(|i| b[i] - a[i]);
    (x * x + z * z).sqrt()
}

pub fn smooth(field: &Field, way: Vec<Place>) -> Vec<[f32; 2]> {
    let way = arcs(field, settle(field, taut(field, &way)));
    // Millimetres.
    way.into_iter()
        .map(|p| p.map(|v| ((v * 1000.0).round() / 1000.0) as f32))
        .collect()
}

/// The cheapest line whose corners are all among these places.
fn taut(field: &Field, way: &[Place]) -> Vec<Place> {
    // For each the cost up to there, and which corner comes before it.
    let mut best: Vec<(f64, usize)> = vec![(0.0, 0)];
    for (i, at) in way.iter().enumerate().skip(1) {
        let mut cheapest = (f64::INFINITY, i - 1);
        // The nearest first: then it is soon known what is too dear.
        for (k, (before, corner)) in best.iter().zip(way).enumerate().rev() {
            let most = cheapest.0 - before.0 - CORNER;
            if most <= distance(*corner, *at) {
                continue;
            }
            let cost = before.0 + CORNER + field.cost(*corner, *at, most);
            if cost < cheapest.0 {
                cheapest = (cost, k);
            }
        }
        best.push(cheapest);
    }
    let mut out: Vec<Place> = way.last().copied().into_iter().collect();
    let mut at = way.len().saturating_sub(1);
    while at > 0 {
        at = best.get(at).map_or(0, |(_, before)| *before);
        out.extend(way.get(at));
    }
    out.reverse();
    out
}

/// The direction from one place to another.
fn heading(a: Place, b: Place) -> f64 {
    (b[0] - a[0]).atan2(b[1] - a[1])
}

/// How far one turns from one direction to another.
fn turn(from: f64, to: f64) -> f64 {
    ((to - from + PI).rem_euclid(TAU) - PI).abs()
}

/// What the turns along a few places cost.
fn bends(places: impl IntoIterator<Item = Place>) -> f64 {
    let mut places = places.into_iter();
    let Some(mut last) = places.next() else {
        return 0.0;
    };
    let (mut direction, mut sum) = (None, 0.0);
    for place in places {
        let next = heading(last, place);
        if let Some(before) = direction {
            sum += turn(before, next).powi(2);
        }
        (last, direction) = (place, Some(next));
    }
    TURN * sum
}

/// Moves the corners to where the way is cheapest, and drops those that do not help.
fn settle(field: &Field, mut way: Vec<Place>) -> Vec<Place> {
    let ring = [0.06, 0.2, 0.6].into_iter().flat_map(|radius: f64| {
        (0..12).map(move |i| {
            let angle = f64::from(i) * PI / 6.0;
            [radius * angle.cos(), radius * angle.sin()]
        })
    });
    let moves: Vec<Place> = std::iter::once([0.0, 0.0]).chain(ring).collect();
    for _ in 0..ROUNDS {
        let mut changed = false;
        let mut k = 1;
        while k + 1 < way.len() {
            let (before, corner, after) = (way[k - 1], way[k], way[k + 1]);
            let (left, right) = (
                &way[k.saturating_sub(2)..k],
                &way[k + 1..way.len().min(k + 3)],
            );
            let near = |corner: Option<Place>| {
                left.iter()
                    .copied()
                    .chain(corner)
                    .chain(right.iter().copied())
            };
            let mut best = (f64::INFINITY, corner);
            let mut now = f64::INFINITY;
            for (i, by) in moves.iter().enumerate() {
                let place = [0, 1].map(|n| corner[n] + by[n]);
                let mut cost = CORNER + bends(near(Some(place)));
                cost += field.cost(before, place, best.0 - cost);
                cost += field.cost(place, after, best.0 - cost);
                if i == 0 {
                    now = cost;
                }
                if cost < best.0 {
                    best = (cost, place);
                }
            }
            let without = bends(near(None));
            let without = without + field.cost(before, after, best.0 - without);
            if without <= best.0 {
                way.remove(k);
                changed = true;
                continue;
            }
            if best.0 < now - 1e-4 {
                way[k] = best.1;
                changed = true;
            }
            k += 1;
        }
        if !changed {
            break;
        }
    }
    way
}

/// Rounds every corner.
fn arcs(field: &Field, way: Vec<Place>) -> Vec<Place> {
    let (Some(first), Some(last)) = (way.first().copied(), way.last().copied()) else {
        return way;
    };
    let mut out = vec![first];
    // Nearly straight on still needs some of the piece between two corners.
    let need = |k: usize| match way.get(k.wrapping_sub(1)..=k + 1) {
        Some([a, b, c]) => turn(heading(*a, *b), heading(*b, *c)).max(0.05),
        _ => 0.0,
    };
    for k in 1..way.len().saturating_sub(1) {
        let Some([before, corner, after]) = way.get(k - 1..=k + 1) else {
            break;
        };
        let (before, corner, after) = (*before, *corner, *after);
        let turned = turn(heading(before, corner), heading(corner, after));
        // Two corners share the piece between them; the sharper one gets more of it.
        let own = need(k);
        let share = |other: f64| {
            if other == 0.0 {
                0.85
            } else {
                own / (own + other)
            }
        };
        let (to, from) = (distance(before, corner), distance(corner, after));
        let mut size = (to * share(need(k - 1)))
            .min(from * share(need(k + 1)))
            .min(ARC);
        loop {
            let a = [0, 1].map(|i| corner[i] + (before[i] - corner[i]) / to * size);
            let b = [0, 1].map(|i| corner[i] + (after[i] - corner[i]) / from * size);
            let fine = (size * 2.0 / PIECE).ceil().min((turned / SLIGHT).ceil());
            let pieces = (turned / SHARP * 1.5).ceil().max(fine).max(2.0) as u32;
            let arc: Vec<Place> = (0..=pieces)
                .map(|i| {
                    let s = f64::from(i) / f64::from(pieces);
                    let (p, q, r) = ((1.0 - s) * (1.0 - s), 2.0 * s * (1.0 - s), s * s);
                    [0, 1].map(|i| p * a[i] + q * corner[i] + r * b[i])
                })
                .collect();
            let cost = |a, b| field.cost(a, b, f64::INFINITY);
            let sharp = cost(a, corner) + cost(corner, b);
            let round: f64 = arc
                .iter()
                .zip(arc.iter().skip(1))
                .map(|(a, b)| cost(*a, *b))
                .sum();
            // The inside of a corner may be a little tighter than the corner, not much.
            if round <= sharp * 1.04 || size < 0.15 {
                // Where one arc ends the next one may begin.
                for place in arc {
                    if out.last().is_none_or(|last| distance(*last, place) > 0.02) {
                        out.push(place);
                    }
                }
                break;
            }
            size *= 0.85;
        }
    }
    // The last place counts more than one just before it.
    if out.len() > 1 && out.last().is_some_and(|p| distance(*p, last) <= 0.02) {
        out.pop();
    }
    out.push(last);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_are_never_more_than_half_a_circle() {
        let up = heading([0.0, 0.0], [0.0, 1.0]);
        let left = heading([0.0, 0.0], [-1.0, 0.0]);
        assert!((turn(up, left) - PI / 2.0).abs() < 1e-12);
        assert!((turn(left, up) - PI / 2.0).abs() < 1e-12);
        assert_eq!(bends([[0.0, 0.0], [0.0, 1.0], [0.0, 5.0]]), 0.0);
    }
}
