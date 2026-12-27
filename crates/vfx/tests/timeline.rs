//! Playing effects on a stage that only writes down what it is asked for:
//! what is shown at which time, loops, stop and cut, particles, ribbons,
//! shake, the darkening of the world and seeking.

use engine::{Camera, EffectShape, Mat4, Quat, Vec2, Vec3};
use ids::AssetId;
use vfx::{Call, Effect, Library, PlayError, Player, Point, Points, Recording, Shake, Stage};

const FAR: Vec3 = Vec3::new(0.0, 0.0, 1000.0);

/// An id for a test, always the same for the same name.
fn known(name: &str) -> AssetId {
    let number = name.bytes().fold(7_u64, |n, byte| {
        n.wrapping_mul(131).wrapping_add(u64::from(byte)) & 0xffff_ffff_ffff
    });
    let text = format!("00000000-0000-4000-8000-{number:012x}");
    text.parse().unwrap()
}

fn library(effects: &[(&str, &str)]) -> Library {
    let mut library = Library::empty();
    for (name, text) in effects {
        let (effect, problems) = Effect::parse(text, None);
        let effect = effect.unwrap_or_else(|| panic!("{name}: {:#?}", problems.errors));
        library.insert(known(name), name, effect);
    }
    library
}

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-4
}

/// One frame at this time: what was asked of the stage, and the shake.
fn frame(player: &mut Player, library: &Library, time: f64, camera: Vec3) -> (Recording, Shake) {
    let mut stage = Recording::new();
    let shake = player.update(&mut stage, library, time, camera);
    (stage, shake)
}

const SHOW: &str = r#"{
  "description": "a light, then a circle",
  "length": 4,
  "points": ["target"],
  "layers": [
    {"name": "light", "kind": "light", "start": 0, "length": 1, "offset": [0, 2, 0],
     "color": [1, 0.5, 0.25], "intensity": [[0, 0], [0.5, 10], [1, 0]], "radius": 12, "size": 0.5},
    {"name": "circle", "kind": "surface", "shape": "quad", "start": 1, "length": 2, "at": "target",
     "offset": [[0, [0, 4, 0]], [1, [0, 2, 0]]], "size": [[0, 1], [1, 3]], "spin": 90, "turn": 10,
     "picture": "runes", "uv_scale": [2, 1], "uv_offset": [0.5, 0], "uv_scroll": [0, 0.25],
     "mask": "noise", "mask_scroll": [1, 0],
     "color": [2, 1, 0.5], "brightness": [[0, 1], [1, 3]],
     "alpha": [[0, 0], [0.5, 1, "out"], [1, 0]], "dissolve": [[0, 1], [1, 0]]}
  ]
}"#;

#[test]
fn each_layer_is_shown_while_it_lasts_and_as_its_curves_say() {
    let library = library(&[("show", SHOW)]);
    let mut player = Player::new();
    let points =
        Points::at(Vec3::new(1.0, 0.0, 0.0)).with("target", Point::at(Vec3::new(10.0, 0.0, 5.0)));
    // The clock of the game is anywhere when the effect begins.
    let id = player.play(&library, known("show"), points, 100.0).unwrap();
    assert_eq!(
        player.playing().collect::<Vec<_>>(),
        [(id, &known("show").into())]
    );

    let (stage, shake) = frame(&mut player, &library, 100.5, FAR);
    assert_eq!(shake, Shake::NONE);
    assert!(stage.surfaces().is_empty());
    let lights = stage.lights();
    assert_eq!(lights.len(), 1);
    assert_eq!(lights[0].position, Vec3::new(1.0, 2.0, 0.0));
    assert_eq!(lights[0].color.to_array(), [1.0, 0.5, 0.25, 1.0]);
    assert_eq!(
        (lights[0].intensity, lights[0].radius, lights[0].size),
        (10.0, 12.0, 0.5)
    );
    assert!(!lights[0].shadows);
    assert_eq!(stage.calls.last(), Some(&Call::ParticleTime(100.5)));
    assert_eq!(player.time_of(id), Some(0.5));

    // Half a second into the circle: a quarter of its life.
    let (stage, _) = frame(&mut player, &library, 101.5, FAR);
    assert!(stage.lights().is_empty());
    let Some(Call::Surface {
        shape,
        transform,
        look,
        picture,
        mask,
    }) = stage.calls.first()
    else {
        panic!("{:?}", stage.calls)
    };
    assert_eq!(*shape, EffectShape::Quad);
    assert_eq!(
        (picture.as_deref(), mask.as_deref()),
        (Some("runes"), Some("noise"))
    );
    let (scale, rotation, position) = transform.to_scale_rotation_translation();
    assert!(close(position, Vec3::new(10.0, 3.5, 5.0)), "{position}");
    assert!(close(scale, Vec3::splat(1.5)), "{scale}");
    // 10 degrees, and 90 more with every second.
    let expected = Quat::from_rotation_y(55f32.to_radians());
    assert!(
        rotation.angle_between(expected) < 1e-3,
        "{rotation} {expected}"
    );
    assert_eq!(look.uv_scale, Vec2::new(2.0, 1.0));
    assert_eq!(look.uv_offset, Vec2::new(0.5, 0.125));
    assert_eq!(look.mask_offset, Vec2::new(0.5, 0.0));
    assert_eq!(look.dissolve, 0.75);
    assert_eq!(look.alpha, 0.75, "half the way, eased out");
    assert_eq!(look.color.to_array(), [3.0, 1.5, 0.75, 1.0]);
    // No graphics card, no pictures.
    assert_eq!((&look.picture, &look.mask), (&None, &None));

    // The first and the last moment of a layer.
    let (stage, _) = frame(&mut player, &library, 101.0, FAR);
    assert!(
        stage.lights().is_empty(),
        "the light ends where the circle begins"
    );
    assert!(stage.surfaces().is_empty(), "an alpha of 0 is not drawn");
    let (stage, _) = frame(&mut player, &library, 102.999, FAR);
    assert_eq!(stage.surfaces().len(), 1);
    let (stage, _) = frame(&mut player, &library, 103.0, FAR);
    assert!(stage.surfaces().is_empty());

    // Between its last layer and its end it shows nothing, then it is gone.
    assert!(player.is_playing(id));
    let (stage, _) = frame(&mut player, &library, 104.0, FAR);
    assert_eq!(stage.calls, [Call::ParticleTime(104.0)]);
    assert!(!player.is_playing(id));
    assert_eq!(player.time_of(id), None);
    assert!(player.take_warnings().is_empty());
}

#[test]
fn an_effect_that_is_not_there_cannot_be_played() {
    let library = library(&[("show", SHOW)]);
    let mut player = Player::new();
    let error = player
        .play(&library, known("shwo"), Points::default(), 0.0)
        .unwrap_err();
    assert_eq!(error, PlayError::Unknown(known("shwo").into()));
    assert!(error
        .to_string()
        .starts_with("there is no effect 00000000-"));
    // Nothing playing: the stage is only told the time.
    let (stage, shake) = frame(&mut player, &library, 3.0, FAR);
    assert_eq!(
        (stage.calls, shake),
        (vec![Call::ParticleTime(3.0)], Shake::NONE)
    );
}

const SHAPES: &str = r#"{
  "description": "one of each shape",
  "length": 1,
  "points": ["target"],
  "layers": [
    {"name": "tilted", "kind": "surface", "shape": "ring", "inner": [[0, 0.2], [1, 0.6]], "offset": [1, 0, 0], "tilt": [90, 0, 0]},
    {"name": "upright", "kind": "surface", "shape": "tube", "top": 0.5, "offset": [1, 0, 0], "upright": true, "size": 2, "scale": [1, 4, 1]},
    {"name": "board", "kind": "surface", "shape": "billboard", "size": 2, "scale": [1, 0.5, 9], "turn": 90},
    {"name": "bolt", "kind": "surface", "shape": "beam", "offset": [0, 3, 0], "to": "target", "to_offset": [0, 1, 0], "size": 0.5, "scale": [0.4, 0.5, 1]},
    {"name": "ray", "kind": "surface", "shape": "beam", "size": 2, "scale": [0.1, 3, 1]},
    {"name": "ball", "kind": "surface", "shape": "sphere"},
    {"name": "half", "kind": "surface", "shape": "dome", "size": 0},
    {"name": "bend", "kind": "surface", "shape": "dome", "alpha": 0, "distort": 0.4}
  ]
}"#;

#[test]
fn surfaces_are_placed_at_their_points_and_turned_with_them() {
    let library = library(&[("shapes", SHAPES)]);
    let mut player = Player::new();
    // The origin looks along X instead of Z: a quarter turn around Y.
    let turned = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let points = Points::new(Point::new(Vec3::new(0.0, 1.0, 0.0), turned))
        .with("target", Point::at(Vec3::new(0.0, 1.0, 8.0)));
    player.play(&library, known("shapes"), points, 0.0).unwrap();
    let (stage, _) = frame(&mut player, &library, 0.5, FAR);
    let surfaces = stage.surfaces();
    assert_eq!(surfaces.len(), 7, "one has no size");

    // Offsets are along the axes of the point: its X is the world's -Z.
    let (shape, place, _) = surfaces[0];
    assert!(matches!(shape, EffectShape::Ring { inner } if (inner - 0.4).abs() < 1e-6));
    assert!(close(
        place.transform_point3(Vec3::ZERO),
        Vec3::new(0.0, 1.0, -1.0)
    ));
    // Tilted by 90 degrees around X, its up lies flat; then turned with the point.
    assert!(close(place.transform_vector3(Vec3::Y), Vec3::X));

    // Upright: neither the offset nor the shape turns with the point.
    let (shape, place, _) = surfaces[1];
    assert_eq!(shape, EffectShape::Tube { top: 0.5 });
    assert!(close(
        place.transform_point3(Vec3::ZERO),
        Vec3::new(1.0, 1.0, 0.0)
    ));
    assert!(close(place.transform_vector3(Vec3::Y), Vec3::Y * 8.0));
    assert!(close(place.transform_vector3(Vec3::X), Vec3::X * 2.0));

    // A billboard: size on the screen and a turn around Z.
    let (shape, place, _) = surfaces[2];
    assert_eq!(shape, EffectShape::Billboard);
    let expected = Mat4::from_translation(Vec3::Y)
        * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0));
    assert!(place.abs_diff_eq(expected, 1e-5));

    // A beam to a point: from its place to there, here half the way.
    let (shape, place, _) = surfaces[3];
    assert_eq!(shape, EffectShape::Beam);
    assert!(close(
        place.transform_point3(Vec3::ZERO),
        Vec3::new(0.0, 4.0, 0.0)
    ));
    let end = Vec3::new(0.0, 2.0, 8.0);
    let half_way = Vec3::new(0.0, 4.0, 0.0).lerp(end, 0.5);
    assert!(close(place.transform_point3(Vec3::Y), half_way));
    assert!(
        (place.transform_vector3(Vec3::X).length() - 0.2).abs() < 1e-5,
        "half its width"
    );

    // A beam by itself: along the Y of its point, as long as size times scale.
    let (_, place, _) = surfaces[4];
    assert!(close(place.transform_vector3(Vec3::Y), Vec3::Y * 6.0));
    assert!((place.transform_vector3(Vec3::X).length() - 0.2).abs() < 1e-5);

    assert_eq!(surfaces[5].0, EffectShape::Sphere);
    // Seen or not, what bends is drawn.
    assert_eq!((surfaces[6].2.alpha, surfaces[6].2.distort), (0.0, 0.4));
}

const PARTICLES: &str = r#"{
  "description": "particles in every way",
  "length": 4,
  "points": ["hand"],
  "layers": [
    {"name": "once", "kind": "particles", "start": 0.5, "length": 1, "burst": 40, "offset": [0, 1, 0],
     "tilt": [0, 0, 90], "area_scale": 3, "style": {"preset": "sparks"}},
    {"name": "again", "kind": "particles", "start": 1, "length": 2, "burst": 7, "every": 0.5, "style": {"life": 1}},
    {"name": "stream", "kind": "particles", "start": 2, "length": 1.5, "at": "hand", "rate": 50, "style": {"life": 1}},
    {"name": "swell", "kind": "particles", "start": 3, "length": 1, "rate": [[0, 0], [1, 200]], "style": {"life": 1}}
  ]
}"#;

/// Plays from 0 to `until` in frames of `step` seconds and gives every burst:
/// which layer (by its count or life), how many, and when.
fn bursts(library: &Library, name: &str, step: f64, until: f64) -> Vec<(u32, f64, Mat4)> {
    let mut player = Player::new();
    player
        .play(library, known(name), Points::default(), 0.0)
        .unwrap();
    let mut all = Vec::new();
    let mut frame_number = 0.0;
    loop {
        let time = (frame_number * step).min(until);
        let (stage, _) = frame(&mut player, library, time, FAR);
        all.extend(
            stage
                .bursts()
                .iter()
                .map(|(count, place, time)| (*count, *time, *place)),
        );
        if time >= until {
            return all;
        }
        frame_number += 1.0;
    }
}

#[test]
fn particles_begin_when_and_where_the_file_says() {
    let library = library(&[("particles", PARTICLES)]);
    let all = bursts(&library, "particles", 1.0 / 60.0, 4.5);
    let of = |count: u32| -> Vec<f64> {
        let fitting = all.iter().filter(|(n, ..)| *n == count);
        fitting.map(|(_, time, _)| *time).collect()
    };
    // A burst once, at the start of its layer.
    assert_eq!(of(40), [0.5]);
    let (_, _, place) = all.iter().find(|(n, ..)| *n == 40).unwrap();
    assert!(close(
        place.transform_point3(Vec3::ZERO),
        Vec3::new(0.0, 1.0, 0.0)
    ));
    // Tilted by 90 degrees around Z, with an area three times the size.
    assert!(close(
        place.transform_vector3(Vec3::Y),
        Vec3::new(-3.0, 0.0, 0.0)
    ));
    // A burst that repeats while its layer lasts, not at its end.
    assert_eq!(of(7), [1.0, 1.5, 2.0, 2.5]);
    // A rate: all of its particles, spread evenly.
    let total: u32 = all.iter().map(|(n, ..)| n).sum();
    let stream_and_swell = total - 40 - 4 * 7;
    assert_eq!(
        stream_and_swell,
        75 + 100,
        "50 a second for 1.5 s, and 0 to 200 over 1 s"
    );
    let stream: Vec<f64> = all
        .iter()
        .filter(|(n, time, _)| *n == 1 && *time < 3.005)
        .map(|b| b.1)
        .collect();
    assert_eq!(stream.len(), 50);
    assert!(stream
        .windows(2)
        .all(|pair| (pair[1] - pair[0] - 0.02).abs() < 0.009));
    // Nothing begins outside the layers.
    assert!(all
        .iter()
        .all(|(_, time, _)| (0.5..=4.0 + 1e-9).contains(time)));
}

#[test]
fn the_particles_do_not_depend_on_the_frame_rate() {
    let library = library(&[("particles", PARTICLES)]);
    let smooth = bursts(&library, "particles", 1.0 / 240.0, 4.5);
    let usual = bursts(&library, "particles", 1.0 / 60.0, 4.5);
    let slow = bursts(&library, "particles", 0.31, 4.5);
    assert_eq!(smooth, usual);
    // A long frame begins every particle that it missed, each with its own time.
    assert_eq!(usual, slow);
}

#[test]
fn a_burst_begins_at_its_own_time_on_the_clock_of_the_game() {
    let library = library(&[("particles", PARTICLES)]);
    let mut player = Player::new();
    player
        .play(&library, known("particles"), Points::default(), 50.0)
        .unwrap();
    frame(&mut player, &library, 50.0, FAR);
    let (stage, _) = frame(&mut player, &library, 50.7, FAR);
    assert_eq!(stage.bursts().len(), 1);
    assert_eq!(stage.bursts()[0].2, 50.5, "not at the time of the frame");
    // The stage is left at the time of the frame.
    assert_eq!(stage.calls.last(), Some(&Call::ParticleTime(50.7)));
}

#[test]
fn an_emitter_moves_with_its_point_also_between_two_frames() {
    let library = library(&[("particles", PARTICLES)]);
    let mut player = Player::new();
    let at = |x: f32| Point::at(Vec3::new(x, 0.0, 0.0));
    let id = player
        .play(
            &library,
            known("particles"),
            Points::default().with("hand", at(0.0)),
            0.0,
        )
        .unwrap();
    frame(&mut player, &library, 2.0, FAR);
    // In the next half second the hand moves five metres.
    assert!(player.set_point(id, "hand", at(5.0)));
    let (stage, _) = frame(&mut player, &library, 2.5, FAR);
    let stream: Vec<(f64, f32)> = stage
        .bursts()
        .iter()
        .filter(|(count, ..)| *count == 1)
        .map(|(_, place, time)| (*time, place.transform_point3(Vec3::ZERO).x))
        .collect();
    assert_eq!(stream.len(), 25);
    for (time, x) in stream {
        let expected = (time - 2.0) / 0.5 * 5.0;
        assert!((f64::from(x) - expected).abs() < 1e-3, "{x} at {time}");
    }
}

const AURA: &str = r#"{
  "description": "turns until it is stopped",
  "length": 2,
  "loop": true,
  "fade_out": 0.5,
  "layers": [
    {"name": "circle", "kind": "surface", "shape": "quad", "spin": 45, "alpha": 0.8, "distort": 0.2},
    {"name": "pulse", "kind": "particles", "start": 0.5, "length": 1, "burst": 5, "every": 0.5},
    {"name": "motes", "kind": "particles", "rate": 10},
    {"name": "light", "kind": "light", "intensity": 4},
    {"name": "hum", "kind": "shake", "strength": 0.1, "reach": 10}
  ]
}"#;

#[test]
fn a_loop_begins_again_until_it_is_stopped() {
    let library = library(&[("aura", AURA)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("aura"), Points::default(), 0.0)
        .unwrap();
    let mut pulses = Vec::new();
    let mut motes = 0;
    for step in 0..=(7 * 60) {
        let time = f64::from(step) / 60.0;
        let (stage, _) = frame(&mut player, &library, time, Vec3::ZERO);
        assert_eq!(stage.surfaces().len(), 1, "at {time}");
        assert_eq!(stage.lights().len(), 1);
        for (count, _, time) in stage.bursts() {
            match count {
                5 => pulses.push(time),
                _ => motes += count,
            }
        }
    }
    // Twice in every round, round after round.
    assert_eq!(pulses, [0.5, 1.0, 2.5, 3.0, 4.5, 5.0, 6.5, 7.0]);
    assert_eq!(motes, 70);
    assert!(player.is_playing(id));
    assert_eq!(player.time_of(id), Some(7.0));

    // The surface is the same in every round: three seconds in is as one second in.
    let mut other = Player::new();
    other
        .play(&library, known("aura"), Points::default(), 0.0)
        .unwrap();
    let (one, _) = frame(&mut other, &library, 1.0, Vec3::ZERO);
    let mut third = Player::new();
    third
        .play(&library, known("aura"), Points::default(), 0.0)
        .unwrap();
    let (three, _) = frame(&mut third, &library, 3.0, Vec3::ZERO);
    assert!(one.surfaces()[0].1.abs_diff_eq(three.surfaces()[0].1, 1e-5));
}

#[test]
fn a_stopped_effect_goes_out_softly_and_a_cut_one_at_once() {
    let library = library(&[("aura", AURA)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("aura"), Points::default(), 0.0)
        .unwrap();
    let (stage, full) = frame(&mut player, &library, 0.4, Vec3::ZERO);
    assert!(stage.particles() > 0);
    assert_eq!(stage.surfaces()[0].2.alpha, 0.8);
    assert!(full.offset.length() > 0.0);

    player.stop(id);
    player.stop(id);
    // Half of the fade later: everything at half strength, and no new particles
    // (the burst at 0.5 does not come).
    let (stage, half) = frame(&mut player, &library, 0.65, Vec3::ZERO);
    assert_eq!(stage.particles(), 0);
    let look = stage.surfaces()[0].2;
    assert!((look.alpha - 0.4).abs() < 1e-5 && (look.distort - 0.1).abs() < 1e-5);
    assert!((stage.lights()[0].intensity - 2.0).abs() < 1e-5);
    assert!(half.offset.length() > 0.0 && half.offset.length() < 0.1);
    assert!(player.is_playing(id));
    // After the fade it is gone.
    let (stage, shake) = frame(&mut player, &library, 0.9, Vec3::ZERO);
    assert_eq!(
        (stage.calls, shake),
        (vec![Call::ParticleTime(0.9)], Shake::NONE)
    );
    assert!(!player.is_playing(id));

    let id = player
        .play(&library, known("aura"), Points::default(), 1.0)
        .unwrap();
    let other = player
        .play(&library, known("aura"), Points::default(), 1.0)
        .unwrap();
    assert_eq!(
        frame(&mut player, &library, 1.2, Vec3::ZERO)
            .0
            .surfaces()
            .len(),
        2
    );
    player.cut(id);
    assert!(!player.is_playing(id) && player.is_playing(other));
    assert_eq!(
        frame(&mut player, &library, 1.3, Vec3::ZERO)
            .0
            .surfaces()
            .len(),
        1
    );
    player.cut_all();
    assert_eq!(
        frame(&mut player, &library, 1.4, Vec3::ZERO).0.calls.len(),
        1
    );
}

const TRAIL: &str = r#"{
  "description": "the trail of a blade",
  "length": 1,
  "points": ["base", "tip"],
  "layers": [
    {"name": "trail", "kind": "ribbon", "from": "base", "to": "tip", "trail": 0.25,
     "start": 0, "length": 0.5, "picture": "slash", "uv_scroll": [1, 0], "color": [1, 2, 3]},
    {"name": "edge", "kind": "ribbon", "from": "base", "to": "tip", "from_offset": [0, 0, 1],
     "part": [0.5, 1], "trail": 0.1, "start": 0, "length": 0.5}
  ]
}"#;

/// The blade at this time: it moves two metres along X in every second, the
/// base at the height 1 and the tip at 2.
fn blade(time: f64) -> Points {
    let x = time as f32 * 2.0;
    Points::default()
        .with("base", Point::at(Vec3::new(x, 1.0, 0.0)))
        .with("tip", Point::at(Vec3::new(x, 2.0, 0.0)))
}

#[test]
fn a_ribbon_follows_its_points_and_forgets_what_is_old() {
    let library = library(&[("trail", TRAIL)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("trail"), blade(0.0), 0.0)
        .unwrap();
    // One edge is no strip yet.
    assert!(frame(&mut player, &library, 0.0, FAR)
        .0
        .ribbons()
        .is_empty());
    let mut stage = Recording::new();
    for step in 1..=20 {
        let time = f64::from(step) * 0.02;
        player.set_points(id, blade(time));
        stage = frame(&mut player, &library, time, FAR).0;
    }
    // At 0.4 s, with a trail of 0.25 s: the edges of 0.16 to 0.4 s, newest first.
    let ribbons = stage.ribbons();
    assert_eq!(ribbons.len(), 2);
    let trail = ribbons[0];
    assert_eq!(trail.len(), 13);
    assert_eq!(
        (trail[0].a, trail[0].b),
        (Vec3::new(0.8, 1.0, 0.0), Vec3::new(0.8, 2.0, 0.0))
    );
    assert_eq!(trail[0].along, 0.0);
    assert!(trail.windows(2).all(|pair| pair[0].along < pair[1].along));
    let oldest = trail[12];
    assert!((oldest.a.x - 0.32).abs() < 1e-5 && (oldest.along - 0.96).abs() < 1e-5);
    // The second ribbon: the outer half of the blade, a base that is offset,
    // and a shorter memory.
    let edge = ribbons[1];
    assert_eq!(edge.len(), 6);
    assert_eq!(
        (edge[0].a, edge[0].b),
        (Vec3::new(0.8, 1.5, 0.5), Vec3::new(0.8, 2.0, 0.0))
    );
    let Call::Ribbon { look, picture, .. } = &stage.calls[0] else {
        panic!()
    };
    assert_eq!(picture.as_deref(), Some("slash"));
    assert!((look.uv_offset.x - 0.4).abs() < 1e-6);

    // After its layer the ribbon follows no more, and runs out.
    for step in 21..=30 {
        let time = f64::from(step) * 0.02;
        player.set_points(id, blade(time));
        stage = frame(&mut player, &library, time, FAR).0;
    }
    let trail = stage.ribbons()[0];
    assert_eq!(stage.ribbons().len(), 1, "the short one is gone at 0.6 s");
    assert!(
        (trail[0].a.x - 0.96).abs() < 1e-5,
        "the last edge of its layer, at 0.48 s"
    );
    assert!((trail[0].along - 0.48).abs() < 1e-5);
    assert_eq!(trail.len(), 7);
    let (stage, _) = frame(&mut player, &library, 0.8, FAR);
    assert!(stage.ribbons().is_empty());
}

#[test]
fn a_ribbon_keeps_the_effect_alive_until_it_has_run_out() {
    let text = TRAIL.replace("\"length\": 0.5", "\"length\": 1");
    let library = library(&[("trail", &text)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("trail"), blade(0.0), 0.0)
        .unwrap();
    for step in 0..=50 {
        let time = f64::from(step) * 0.02;
        player.set_points(id, blade(time));
        frame(&mut player, &library, time, FAR);
    }
    assert!(player.is_playing(id), "at its end, with a trail behind it");
    let (stage, _) = frame(&mut player, &library, 1.1, FAR);
    assert_eq!(stage.ribbons().len(), 1);
    assert!(player.is_playing(id));
    frame(&mut player, &library, 1.3, FAR);
    assert!(!player.is_playing(id));
}

#[test]
fn many_fast_frames_do_not_make_a_ribbon_of_thousands_of_edges() {
    let library = library(&[("trail", TRAIL)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("trail"), blade(0.0), 0.0)
        .unwrap();
    let mut stage = Recording::new();
    for step in 0..=400 {
        let time = f64::from(step) * 0.001;
        player.set_points(id, blade(time));
        stage = frame(&mut player, &library, time, FAR).0;
    }
    let trail = stage.ribbons()[0];
    assert!((40..=52).contains(&trail.len()), "{}", trail.len());
    // The newest edge is where the blade is now.
    assert_eq!(trail[0].a.x, 0.8);
}

const QUAKE: &str = r#"{
  "description": "the ground shakes",
  "length": 2,
  "points": ["target"],
  "layers": [
    {"name": "rumble", "kind": "shake", "at": "target", "strength": [[0, 0.5], [1, 0]], "turn": 2, "frequency": 15, "reach": 20}
  ]
}"#;

#[test]
fn shake_is_strongest_at_its_point_and_gone_beyond_its_reach() {
    let library = library(&[("quake", QUAKE)]);
    let target = Vec3::new(100.0, 0.0, 0.0);
    let shake_at = |distance: f32, time: f64| {
        let mut player = Player::new();
        let points = Points::default().with("target", Point::at(target));
        player.play(&library, known("quake"), points, 0.0).unwrap();
        frame(&mut player, &library, time, target + Vec3::Z * distance).1
    };
    let near = shake_at(0.0, 0.3);
    assert!(near.offset.length() > 0.01 && near.offset.abs().max_element() <= 0.5 * 0.85 + 1e-6);
    assert!(near.turn.length() > 0.0 && near.turn.abs().max_element() <= 2f32.to_radians());
    // The same time shakes the same way; another time another way.
    assert_eq!(shake_at(0.0, 0.3), near);
    assert_ne!(shake_at(0.0, 0.33).offset, near.offset);
    // Half way to its reach it is a quarter as strong, in the same direction.
    let half = shake_at(10.0, 0.3);
    assert!((half.offset - near.offset * 0.25).length() < 1e-6);
    assert!((half.turn - near.turn * 0.25).length() < 1e-6);
    assert_eq!(shake_at(20.0, 0.3), Shake::NONE);
    assert_eq!(shake_at(500.0, 0.3), Shake::NONE);
    // The strength follows its curve to nothing.
    assert!(shake_at(0.0, 1.9).offset.length() < 0.03);
}

#[test]
fn the_shake_of_several_effects_adds_up_and_moves_the_camera() {
    let library = library(&[("quake", QUAKE)]);
    let mut player = Player::new();
    let points = || Points::default().with("target", Point::at(Vec3::ZERO));
    player
        .play(&library, known("quake"), points(), 0.0)
        .unwrap();
    let (_, one) = frame(&mut player, &library, 0.3, Vec3::ZERO);
    let mut player = Player::new();
    player
        .play(&library, known("quake"), points(), 0.0)
        .unwrap();
    player
        .play(&library, known("quake"), points(), 0.0)
        .unwrap();
    let (_, two) = frame(&mut player, &library, 0.3, Vec3::ZERO);
    assert!((two.offset - one.offset * 2.0).length() < 1e-6);

    let camera = Camera::look_at(Vec3::new(0.0, 3.0, 8.0), Vec3::ZERO);
    let shaken = two.apply(camera);
    assert_eq!(shaken.position, camera.position + two.offset);
    assert_ne!(
        shaken.target - shaken.position,
        camera.target - camera.position
    );
}

const DUSK: &str = r#"{
  "description": "the world goes dark around the target",
  "length": 2,
  "fade_out": 0.5,
  "points": ["target"],
  "layers": [
    {"name": "dark", "kind": "dim", "at": "target", "start": 0.5, "length": 1,
     "amount": [[0, 0], [0.5, 0.8], [1, 0.4]], "reach": 20},
    {"name": "a little", "kind": "dim", "at": "target", "amount": 0.1, "reach": 20}
  ]
}"#;

#[test]
fn the_world_is_darkest_at_the_point_and_as_bright_as_ever_beyond_the_reach() {
    let library = library(&[("dusk", DUSK)]);
    let target = Vec3::new(100.0, 0.0, 0.0);
    let dim_at = |distance: f32, time: f64| {
        let mut player = Player::new();
        let points = Points::default().with("target", Point::at(target));
        player.play(&library, known("dusk"), points, 0.0).unwrap();
        frame(&mut player, &library, time, target + Vec3::Z * distance).0
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    // Of two layers the stronger counts, not their sum, and it is asked for once.
    let dark = dim_at(0.0, 1.0);
    assert!(near(dark.dimmed(), 0.8), "{}", dark.dimmed());
    let asked = |stage: &Recording| {
        let dims = stage.calls.iter().filter(|c| matches!(c, Call::Dim(_)));
        dims.count()
    };
    assert_eq!(asked(&dark), 1);
    // Before and after the strong layer only the weak one is left.
    assert!(near(dim_at(0.0, 0.25).dimmed(), 0.1));
    assert!(near(dim_at(0.0, 1.75).dimmed(), 0.1));
    // The curve: half way up to its peak.
    assert!(near(dim_at(0.0, 0.75).dimmed(), 0.4));
    // Half way to its reach a quarter is left, as with a shake.
    assert!(near(dim_at(10.0, 1.0).dimmed(), 0.2));
    // Beyond it nothing is asked of the stage at all.
    for distance in [20.0, 500.0] {
        let far = dim_at(distance, 1.0);
        assert_eq!((far.dimmed(), asked(&far)), (0.0, 0));
    }
}

#[test]
fn darkness_ends_with_its_effect_and_fades_when_that_is_stopped() {
    let library = library(&[("dusk", DUSK)]);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let mut player = Player::new();
    let points = || Points::default().with("target", Point::at(Vec3::ZERO));
    // Two effects at once are no darker than one.
    let id = player.play(&library, known("dusk"), points(), 0.0).unwrap();
    let other = player.play(&library, known("dusk"), points(), 0.0).unwrap();
    let (stage, _) = frame(&mut player, &library, 1.0, Vec3::ZERO);
    assert!(near(stage.dimmed(), 0.8));
    player.cut(other);
    // Stopped, it goes out within `fade_out`...
    player.stop(id);
    let (stage, _) = frame(&mut player, &library, 1.25, Vec3::ZERO);
    assert!(near(stage.dimmed(), 0.6 * 0.5), "{}", stage.dimmed());
    // ...and then nothing asks for darkness any more.
    let (stage, _) = frame(&mut player, &library, 1.6, Vec3::ZERO);
    assert_eq!(stage.calls, vec![Call::ParticleTime(1.6)]);

    // The same at the end of an effect that plays to its end.
    let mut player = Player::new();
    player.play(&library, known("dusk"), points(), 0.0).unwrap();
    let (stage, _) = frame(&mut player, &library, 1.9, Vec3::ZERO);
    assert!(near(stage.dimmed(), 0.1));
    let (stage, _) = frame(&mut player, &library, 2.0, Vec3::ZERO);
    assert_eq!(stage.calls, vec![Call::ParticleTime(2.0)]);
}

const BLAST: &str = r#"{
  "description": "the picture goes white around the target",
  "length": 2,
  "fade_out": 0.5,
  "points": ["target"],
  "layers": [
    {"name": "white", "kind": "flash", "at": "target", "start": 0.5, "length": 1,
     "color": [[0, [1, 1, 1]], [1, [1, 0.5, 0]]],
     "amount": [[0, 1], [0.5, 0.8], [1, 0.4]], "reach": 20},
    {"name": "a little red", "kind": "flash", "at": "target", "color": [1, 0, 0], "amount": 0.1,
     "reach": 20}
  ]
}"#;

const GLARE: &str = r#"{
  "description": "a weaker flash of another colour",
  "length": 2,
  "layers": [{"name": "blue", "kind": "flash", "color": [0, 0, 1], "amount": 0.5}]
}"#;

#[test]
fn a_flash_fills_the_picture_at_the_point_and_is_not_seen_beyond_the_reach() {
    let library = library(&[("blast", BLAST)]);
    let target = Vec3::new(100.0, 0.0, 0.0);
    let flash_at = |distance: f32, time: f64| {
        let mut player = Player::new();
        let points = Points::default().with("target", Point::at(target));
        player.play(&library, known("blast"), points, 0.0).unwrap();
        frame(&mut player, &library, time, target + Vec3::Z * distance).0
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let asked = |stage: &Recording| {
        let flashes = stage
            .calls
            .iter()
            .filter(|c| matches!(c, Call::Flash { .. }));
        flashes.count()
    };
    // Of two layers the stronger counts, with its colour, not a mixture, and
    // it is asked for once.
    let white = flash_at(0.0, 0.5);
    assert_eq!(white.flashed(), Some(([1.0, 1.0, 1.0], 1.0)));
    assert_eq!(asked(&white), 1);
    // The curves of the amount and of the colour, half way.
    let (color, amount) = flash_at(0.0, 1.0).flashed().unwrap();
    assert!(near(amount, 0.8), "{amount}");
    assert!(near(color[1], 0.75) && near(color[2], 0.5), "{color:?}");
    // Before and after the strong layer only the weak one is left.
    assert_eq!(flash_at(0.0, 0.25).flashed(), Some(([1.0, 0.0, 0.0], 0.1)));
    assert_eq!(flash_at(0.0, 1.75).flashed(), Some(([1.0, 0.0, 0.0], 0.1)));
    // Half way to its reach a quarter is left, as with a shake; the colour
    // is the same.
    let (color, amount) = flash_at(10.0, 0.5).flashed().unwrap();
    assert!(near(amount, 0.25), "{amount}");
    assert_eq!(color, [1.0, 1.0, 1.0]);
    // Beyond it nothing is asked of the stage at all.
    for distance in [20.0, 500.0] {
        let far = flash_at(distance, 0.5);
        assert_eq!((far.flashed(), asked(&far)), (None, 0));
    }
}

#[test]
fn a_flash_ends_with_its_effect_and_fades_when_that_is_stopped() {
    let library = library(&[("blast", BLAST), ("glare", GLARE)]);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let mut player = Player::new();
    let points = || Points::default().with("target", Point::at(Vec3::ZERO));
    // Of two effects at once the stronger counts, whichever began first.
    let glare = player
        .play(&library, known("glare"), points(), 0.0)
        .unwrap();
    let id = player
        .play(&library, known("blast"), points(), 0.0)
        .unwrap();
    let (stage, _) = frame(&mut player, &library, 0.25, Vec3::ZERO);
    assert_eq!(stage.flashed(), Some(([0.0, 0.0, 1.0], 0.5)));
    let (stage, _) = frame(&mut player, &library, 1.0, Vec3::ZERO);
    let (color, amount) = stage.flashed().unwrap();
    assert!(
        near(amount, 0.8) && near(color[0], 1.0),
        "{color:?} {amount}"
    );
    let flashes = stage
        .calls
        .iter()
        .filter(|c| matches!(c, Call::Flash { .. }));
    assert_eq!(flashes.count(), 1);
    player.cut(glare);
    // Stopped, it goes out within `fade_out` and keeps its colour...
    player.stop(id);
    let (stage, _) = frame(&mut player, &library, 1.25, Vec3::ZERO);
    let (color, amount) = stage.flashed().unwrap();
    assert!(near(amount, 0.6 * 0.5), "{amount}");
    assert!(near(color[1], 0.625), "{color:?}");
    // ...and then nothing asks for it any more.
    let (stage, _) = frame(&mut player, &library, 1.6, Vec3::ZERO);
    assert_eq!(stage.calls, vec![Call::ParticleTime(1.6)]);

    // The same at the end of an effect that plays to its end.
    let mut player = Player::new();
    player
        .play(&library, known("blast"), points(), 0.0)
        .unwrap();
    let (stage, _) = frame(&mut player, &library, 1.9, Vec3::ZERO);
    assert_eq!(stage.flashed(), Some(([1.0, 0.0, 0.0], 0.1)));
    let (stage, _) = frame(&mut player, &library, 2.0, Vec3::ZERO);
    assert_eq!(stage.calls, vec![Call::ParticleTime(2.0)]);
}

const SPELL: &str = r#"{
  "description": "a bit of everything, to seek in",
  "length": 3,
  "points": ["base", "tip"],
  "layers": [
    {"name": "circle", "kind": "surface", "shape": "quad", "start": 0.5, "length": 2, "spin": 30,
     "alpha": [[0, 0], [0.5, 1], [1, 0]], "picture": "runes", "uv_scroll": [0.1, 0.2]},
    {"name": "burst", "kind": "particles", "start": 1, "length": 1, "burst": 30, "every": 0.25, "style": {"life": [0.5, 1]}},
    {"name": "stream", "kind": "particles", "start": 0, "length": 3, "rate": [[0, 10], [1, 90]], "at": "tip", "style": {"life": 0.5}},
    {"name": "trail", "kind": "ribbon", "from": "base", "to": "tip", "trail": 0.3},
    {"name": "light", "kind": "light", "start": 1, "length": 2, "intensity": [[0, 8], [1, 0]], "flicker": 0.3},
    {"name": "shake", "kind": "shake", "start": 1, "length": 1, "strength": 0.2},
    {"name": "dark", "kind": "dim", "start": 0.5, "length": 2, "amount": [[0, 0], [0.5, 0.8], [1, 0]]},
    {"name": "white", "kind": "flash", "start": 1, "length": 1.5, "color": [[0, [1, 1, 1]], [1, [1, 0.5, 0]]],
     "amount": [[0, 1], [1, 0]]}
  ]
}"#;

/// What a stage holds at `end` after these calls: the particles that are
/// still alive, and everything else that was asked for last.
fn alive(calls: &[Call], end: f64) -> Vec<Call> {
    let lives = |call: &&Call| match call {
        Call::Burst { style, time, .. } => time + f64::from(style.life.end) > end,
        Call::ParticleTime(_) | Call::ClearParticles => false,
        _ => true,
    };
    calls.iter().filter(lives).cloned().collect()
}

#[test]
fn seeking_gives_the_same_as_playing_straight_through() {
    let library = library(&[("spell", SPELL)]);
    for end in [0.0, 0.3, 1.0, 1.26, 2.2, 2.999] {
        // Straight through, in the steps that a seek plays again in.
        let mut player = Player::new();
        let id = player
            .play(&library, known("spell"), blade(0.0), 0.0)
            .unwrap();
        let mut played = Recording::new();
        let mut step = 0.0;
        let shake = loop {
            let time = (step / vfx::REPLAY_STEPS).min(end);
            player.set_points(id, blade(time));
            // Surfaces, ribbons and lights are those of the last frame only.
            played
                .calls
                .retain(|call| matches!(call, Call::Burst { .. }));
            let shake = player.update(&mut played, &library, time, Vec3::ZERO);
            if time >= end {
                break shake;
            }
            step += 1.0;
        };

        let mut player = Player::new();
        let id = player
            .play(&library, known("spell"), blade(0.0), 0.0)
            .unwrap();
        // Somewhere else first, to show that nothing of it is left.
        let mut sought = Recording::new();
        player.update(&mut sought, &library, 2.5, Vec3::ZERO);
        sought.clear();
        assert!(
            player.seek_with(&mut sought, &library, id, end, end, |time, points| {
                *points = blade(time)
            })
        );
        assert_eq!(sought.calls.first(), Some(&Call::ClearParticles));
        assert_eq!(sought.calls.last(), Some(&Call::ParticleTime(end)));
        assert!(sought.surfaces().is_empty(), "a seek draws nothing");
        let shake_after = player.update(&mut sought, &library, end, Vec3::ZERO);

        assert_eq!(
            alive(&sought.calls, end),
            alive(&played.calls, end),
            "at {end}"
        );
        assert_eq!(shake_after, shake);
        assert_eq!(player.time_of(id), Some(end));
    }
}

#[test]
fn seeking_backwards_begins_the_particles_again() {
    let library = library(&[("spell", SPELL)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("spell"), blade(0.0), 10.0)
        .unwrap();
    frame(&mut player, &library, 12.0, FAR);

    // Back to 1.1 s, shown at 12.5 on the clock: only what still lives then.
    let mut stage = Recording::new();
    assert!(player.seek(&mut stage, &library, id, 1.1, 12.5));
    assert_eq!(stage.calls[0], Call::ClearParticles);
    let bursts = stage.bursts();
    assert!(!bursts.is_empty());
    // On the clock, the effect now began at 11.4.
    let thirty: Vec<f64> = bursts.iter().filter(|b| b.0 == 30).map(|b| b.2).collect();
    assert_eq!(thirty.len(), 1);
    assert!((thirty[0] - 12.4).abs() < 1e-9);
    assert!(bursts
        .iter()
        .all(|(_, _, time)| *time > 12.5 - 1.0 && *time <= 12.5));
    assert_eq!(stage.calls.last(), Some(&Call::ParticleTime(12.5)));

    // From there it plays on as usual.
    let (stage, _) = frame(&mut player, &library, 12.5, FAR);
    assert_eq!(
        stage.particles(),
        0,
        "the seek has begun everything up to here"
    );
    assert!((stage.surfaces()[0].2.alpha - 0.6).abs() < 1e-5);
    let (stage, _) = frame(&mut player, &library, 12.7, FAR);
    assert!(stage
        .bursts()
        .iter()
        .any(|(count, _, time)| *count == 30 && (*time - 12.65).abs() < 1e-9));

    // An effect that is not playing cannot be sought in.
    player.cut(id);
    assert!(!player.seek(&mut Recording::new(), &library, id, 0.5, 13.0));
}

#[test]
fn seeking_far_into_a_loop_plays_only_the_last_rounds_again() {
    let library = library(&[("aura", AURA)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("aura"), Points::default(), 0.0)
        .unwrap();
    let mut stage = Recording::new();
    assert!(player.seek(&mut stage, &library, id, 5000.75, 5000.75));
    // Particles live for two seconds at most: nothing older is begun.
    let bursts = stage.bursts();
    assert!(bursts.iter().all(|(_, _, time)| *time > 4998.75));
    let pulses: Vec<f64> = bursts.iter().filter(|b| b.0 == 5).map(|b| b.2).collect();
    assert_eq!(pulses, [4999.0, 5000.5]);
    let (stage, _) = frame(&mut player, &library, 5000.75, Vec3::ZERO);
    assert_eq!(stage.surfaces().len(), 1);
}

#[test]
fn a_held_effect_stays_after_its_end_for_an_editor_to_seek_in() {
    let library = library(&[("show", SHOW)]);
    let mut player = Player::new();
    let id = player
        .play(&library, known("show"), Points::default(), 0.0)
        .unwrap();
    assert!(player.set_held(id, true));
    let (stage, _) = frame(&mut player, &library, 9.0, FAR);
    assert_eq!(stage.calls.len(), 1, "after its end it shows nothing");
    assert!(player.is_playing(id));
    // The slider is dragged back; the clock of the editor stands still.
    let mut stage = Recording::new();
    assert!(player.seek(&mut stage, &library, id, 2.0, 9.0));
    player.update(&mut stage, &library, 9.0, FAR);
    assert_eq!(stage.surfaces().len(), 1);
    assert_eq!(stage.surfaces()[0].2.alpha, 1.0);
    // A stop ends it all the same.
    player.stop(id);
    frame(&mut player, &library, 9.4, FAR);
    assert!(!player.is_playing(id));
}

#[test]
fn a_point_that_was_not_given_is_the_origin_and_is_reported_once() {
    let library = library(&[("show", SHOW)]);
    let mut player = Player::new();
    let origin = Vec3::new(3.0, 0.0, 3.0);
    let points = Points::at(origin).with("targte", Point::at(Vec3::ONE));
    let id = player.play(&library, known("show"), points, 0.0).unwrap();
    let (stage, _) = frame(&mut player, &library, 2.0, FAR);
    let place = stage.surfaces()[0].1.transform_point3(Vec3::ZERO);
    assert!(close(place, origin + Vec3::Y * 3.0), "{place}");
    assert_eq!(
        player.take_warnings(),
        [
            "effect \"show\" plays without its point \"target\": the origin is used instead",
            "effect \"show\" was given the point \"targte\", which it does not have",
        ]
    );
    frame(&mut player, &library, 2.1, FAR);
    assert!(player.take_warnings().is_empty(), "once is enough");

    // Given later, it is used; and the origin can be moved by its name.
    assert!(player.set_point(id, "target", Point::at(Vec3::new(0.0, 0.0, 50.0))));
    let (stage, _) = frame(&mut player, &library, 2.5, FAR);
    assert!((stage.surfaces()[0].1.transform_point3(Vec3::ZERO).z - 50.0).abs() < 1e-4);
    assert!(!player.set_point(vfx_id_that_never_was(), "target", Point::default()));
}

/// The id of an effect in another player, which this one does not know.
fn vfx_id_that_never_was() -> vfx::EffectId {
    let library = library(&[("show", SHOW)]);
    let mut other = Player::new();
    for _ in 0..50 {
        other
            .play(&library, known("show"), Points::default(), 0.0)
            .unwrap();
    }
    other
        .play(&library, known("show"), Points::default(), 0.0)
        .unwrap()
}

#[test]
fn a_playing_effect_follows_its_file() {
    let mut library = library(&[("show", SHOW)]);
    let mut player = Player::new();
    let points = Points::default().with("target", Point::default());
    let id = player.play(&library, known("show"), points, 0.0).unwrap();
    assert_eq!(
        frame(&mut player, &library, 2.0, FAR).0.surfaces()[0].0,
        EffectShape::Quad
    );
    // The file is saved with another shape while the effect plays.
    let (changed, _) = Effect::parse(&SHOW.replace("\"quad\"", "\"dome\""), None);
    library.insert(known("show"), "show", changed.unwrap());
    assert_eq!(
        frame(&mut player, &library, 2.1, FAR).0.surfaces()[0].0,
        EffectShape::Dome
    );
    assert!(player.is_playing(id));
    // The file is removed.
    let library = Library::empty();
    let (stage, _) = frame(&mut player, &library, 2.2, FAR);
    assert_eq!(stage.calls.len(), 1);
    assert!(!player.is_playing(id));
    assert_eq!(
        player.take_warnings(),
        ["effect \"show\" was playing when its file went away"]
    );
}

#[test]
fn a_clock_that_runs_backwards_shows_the_surfaces_of_then_and_begins_no_particles() {
    let library = library(&[("spell", SPELL)]);
    let mut player = Player::new();
    player
        .play(&library, known("spell"), blade(0.0), 0.0)
        .unwrap();
    frame(&mut player, &library, 2.0, FAR);
    let (stage, _) = frame(&mut player, &library, 1.5, FAR);
    assert_eq!(stage.particles(), 0);
    assert_eq!(stage.surfaces()[0].2.alpha, 1.0);
    // And before it began, nothing.
    let (stage, _) = frame(&mut player, &library, -1.0, FAR);
    assert_eq!(stage.calls.len(), 1);
}

#[test]
fn a_layer_that_is_not_enabled_is_not_played() {
    let text = AURA.replace("\"spin\": 45,", "\"spin\": 45, \"enabled\": false,");
    let text = text.replace("\"rate\": 10", "\"rate\": 10, \"enabled\": false");
    let library = library(&[("aura", &text)]);
    let mut player = Player::new();
    player
        .play(&library, known("aura"), Points::default(), 0.0)
        .unwrap();
    let (stage, _) = frame(&mut player, &library, 0.4, Vec3::ZERO);
    assert!(stage.surfaces().is_empty());
    assert_eq!(stage.particles(), 0);
    assert_eq!(stage.lights().len(), 1);
}

/// The trait can be used as an object too.
#[test]
fn a_recording_is_a_stage() {
    let mut recording = Recording::new();
    let stage: &mut dyn Stage = &mut recording;
    stage.clear_particles();
    stage.particle_time(1.0);
    assert_eq!(
        recording.calls,
        [Call::ClearParticles, Call::ParticleTime(1.0)]
    );
}

const CLOUD: &str = r#"{
  "description": "a cloud that stands up", "length": 4, "points": ["target"],
  "layers": [
    {"name": "cloud", "kind": "plume", "form": "mushroom", "at": "target", "offset": [0, 1, 0],
     "start": 1, "length": 2, "size": 2, "cap_height": [[0, 4], [1, 30]], "cap_radius": 12,
     "alpha": [[0, 1], [1, 0]], "heat": [[0, 1], [1, 0]], "roll_speed": 0.5, "rise": [[0, 0], [1, 6]]}
  ]
}"#;

#[test]
fn a_cloud_of_smoke_is_shown_as_its_curves_say() {
    let library = library(&[("cloud", CLOUD)]);
    let mut player = Player::new();
    let points = Points::new(Point::at(Vec3::ZERO)).with("target", Point::at(Vec3::X * 5.0));
    player.play(&library, known("cloud"), points, 0.0).unwrap();
    let (before, _) = frame(&mut player, &library, 0.5, FAR);
    assert!(before.plumes().is_empty());
    let (stage, _) = frame(&mut player, &library, 2.0, FAR);
    let plumes = stage.plumes();
    let (place, plume) = plumes[0];
    assert!(close(
        place.transform_point3(Vec3::ZERO),
        Vec3::new(5.0, 1.0, 0.0)
    ));
    assert!(close(place.transform_vector3(Vec3::Y), Vec3::Y * 2.0));
    let engine::PlumeForm::Mushroom {
        cap_height,
        cap_radius,
        ..
    } = plume.form
    else {
        panic!("not a mushroom");
    };
    assert!((cap_height - 17.0).abs() < 1e-3 && cap_radius == 12.0);
    assert!((plume.alpha - 0.5).abs() < 1e-3 && (plume.heat - 0.5).abs() < 1e-3);
    // One second of the layer has passed.
    assert!((plume.roll - 0.5).abs() < 1e-3 && (plume.rise - 3.0).abs() < 1e-3);
    let (after, _) = frame(&mut player, &library, 3.5, FAR);
    assert!(after.plumes().is_empty());
}

const HEARD: &str = r#"{
  "description": "a bang, and a hum that goes on",
  "length": 4,
  "points": ["target"],
  "layers": [
    {"name": "bang", "kind": "sound", "start": 1, "length": 1, "at": "target", "sound": "bang",
     "volume": 0.8, "reach": 100},
    {"name": "hum", "kind": "sound", "start": 2, "length": 2, "sound": "hum", "loop": true,
     "volume": [[0, 0], [0.5, 1], [1, 0]]}
  ]
}"#;

#[test]
fn a_sound_begins_once_and_one_that_goes_on_is_heard_in_every_frame() {
    let library = library(&[("heard", HEARD)]);
    let mut player = Player::new();
    let points = Points::new(Point::at(Vec3::ZERO)).with("target", Point::at(Vec3::X * 5.0));
    let id = player.play(&library, known("heard"), points, 10.0).unwrap();
    let (before, _) = frame(&mut player, &library, 10.9, FAR);
    assert!(before.sounds().is_empty() && before.hums().is_empty());
    // The frame in which its layer starts.
    let (stage, _) = frame(&mut player, &library, 11.05, FAR);
    assert_eq!(stage.sounds(), ["bang"]);
    let bang = stage.calls.iter().find_map(|call| match call {
        Call::Sound {
            place,
            volume,
            reach,
            ..
        } => Some((*place, *volume, *reach)),
        _ => None,
    });
    assert_eq!(bang, Some((Vec3::X * 5.0, 0.8, 100.0)));
    // Not again while the layer lasts.
    let (after, _) = frame(&mut player, &library, 11.5, FAR);
    assert!(after.sounds().is_empty());
    // The other one in every frame, as loud as its curve says.
    let (stage, _) = frame(&mut player, &library, 12.5, FAR);
    assert_eq!(stage.hums(), [("hum", 0.5)]);
    let (stage, _) = frame(&mut player, &library, 13.0, FAR);
    assert_eq!(stage.hums(), [("hum", 1.0)]);
    // Set back to before the bang, nothing is heard of the way there...
    let mut stage = Recording::new();
    player.seek(&mut stage, &library, id, 3.0, 20.0);
    assert!(stage.sounds().is_empty());
    // ...and one that would have begun long ago is left out after a long frame.
    player.seek(&mut stage, &library, id, 0.0, 30.0);
    let (late, _) = frame(&mut player, &library, 33.0, FAR);
    assert!(late.sounds().is_empty());
}

#[test]
fn a_decal_and_what_comes_of_particles_are_read() {
    let text = r#"{"description": "stones", "length": 3, "layers": [
      {"name": "mark", "kind": "surface", "shape": "decal", "size": 4, "scale": [1, 0.25, 1]},
      {"name": "stones", "kind": "particles", "burst": 10, "style": {"sprite": "shard", "life": 2,
       "floor": -1, "bounce": 0.4, "then_at": "landing", "then_count": 3,
       "then": {"sprite": "puff", "life": [0.5, 1.5]}}}]}"#;
    let library = library(&[("stones", text)]);
    let mut player = Player::new();
    player
        .play(&library, known("stones"), Points::at(Vec3::ZERO), 0.0)
        .unwrap();
    let (stage, _) = frame(&mut player, &library, 0.1, FAR);
    let surfaces = stage.surfaces();
    assert_eq!(surfaces[0].0, EffectShape::Decal);
    assert!(close(
        surfaces[0].1.transform_vector3(Vec3::ONE),
        Vec3::new(4.0, 1.0, 4.0)
    ));
    let style = stage.calls.iter().find_map(|call| match call {
        Call::Burst { style, .. } => Some(style.clone()),
        _ => None,
    });
    let style = style.expect("a burst");
    assert_eq!((style.floor, style.bounce), (Some(-1.0), 0.4));
    // The stones and their dust: so long is something of them there.
    assert_eq!(engine::longest_life(&style), 3.5);
    let child = style.child.expect("what comes of them");
    assert_eq!((child.count, child.at), (3, engine::ChildAt::Landing));
    assert_eq!(child.style.sprite, engine::ParticleSprite::Puff);

    let wrong = |style: &str| {
        let text = format!(
            r#"{{"description": "x", "length": 1, "layers": [{{"name": "a", "kind": "particles", "burst": 1, "style": {style}}}]}}"#
        );
        let (effect, problems) = Effect::parse(&text, None);
        assert!(effect.is_none(), "{style}");
        problems.errors.join("\n")
    };
    assert!(wrong(r#"{"bounce": 0.5}"#).contains("without a \"floor\""));
    assert!(wrong(r#"{"then_at": "landing", "then": {}}"#).contains("needs a \"floor\""));
    assert!(wrong(r#"{"then_count": 2}"#).contains("without \"then\""));
    assert!(wrong(r#"{"then": {"then": {}}}"#).contains("cannot leave particles behind"));
}
