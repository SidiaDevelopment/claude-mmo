//! From the JSON of a `.vfx` file to an [`Effect`]. Everything that is wrong
//! is collected, not only the first thing, so that one look at the messages is
//! enough to put the file right.

use std::collections::BTreeSet;
use std::ops::Range;

use std::sync::Arc;

use engine::{
    ChildAt, Color, EffectBlend, ParticleChild, ParticleSprite, ParticleStyle, SpawnArea, Vec3,
};
use serde_json::Value;

use crate::curve::{describe, number, Curve, Piece};
use crate::effect::{
    DimLayer, Effect, FlashLayer, Layer, LayerKind, LightLayer, Look, ParticlesLayer, Placement,
    PlumeLayer, PlumeShape, RibbonLayer, ShakeLayer, Shape, SoundLayer, SurfaceLayer,
};
use crate::read::{unknown, Fields, Limit, Problems, ANY};

/// The longest effect, in seconds.
const LONGEST: f32 = 600.0;
/// More particles than this are not asked for at once.
pub const MOST_IN_A_BURST: u32 = 5000;
/// Above this many alive at once, a layer is warned about.
const MANY_PARTICLES: f32 = 6000.0;

const KINDS: [&str; 9] = [
    "particles",
    "surface",
    "ribbon",
    "light",
    "shake",
    "dim",
    "flash",
    "plume",
    "sound",
];
const FORMS: [&str; 2] = ["ball", "mushroom"];
const BLENDS: [(&str, EffectBlend); 2] = [
    ("additive", EffectBlend::Additive),
    ("alpha", EffectBlend::Alpha),
];
const SPRITES: [(&str, ParticleSprite); 10] = [
    ("dot", ParticleSprite::Dot),
    ("smoke", ParticleSprite::Smoke),
    ("flame", ParticleSprite::Flame),
    ("spark", ParticleSprite::Spark),
    ("star", ParticleSprite::Star),
    ("ring", ParticleSprite::Ring),
    ("shard", ParticleSprite::Shard),
    ("flare", ParticleSprite::Flare),
    ("blaze", ParticleSprite::Blaze),
    ("puff", ParticleSprite::Puff),
];
const CHILD_AT: [(&str, ChildAt); 2] = [("end", ChildAt::End), ("landing", ChildAt::Landing)];
/// So many particles at most come of one.
const MOST_CHILDREN: f32 = 50.0;
const PRESETS: [&str; 6] = ["default", "smoke", "fire", "dust", "sparks", "magic"];
const SHAPES: [&str; 8] = [
    "quad",
    "billboard",
    "beam",
    "ring",
    "sphere",
    "dome",
    "tube",
    "decal",
];
const AREAS: [&str; 5] = ["ball", "disc", "ring", "gate", "shell"];

/// What the layers of one effect have in common.
struct Shared<'a> {
    points: &'a [String],
    pictures: Option<&'a BTreeSet<String>>,
}

pub(crate) fn parse(
    text: &str,
    pictures: Option<&BTreeSet<String>>,
    settings: &crate::Settings,
) -> (Option<Effect>, Problems) {
    let mut problems = Problems::default();
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            problems.errors.push(format!("is not sound JSON: {error}"));
            return (None, problems);
        }
    };
    let Some(map) = value.as_object() else {
        problems.errors.push(format!(
            "expected an object {{ ... }} with the effect, found {}",
            describe(&value)
        ));
        return (None, problems);
    };
    let mut f = Fields::new(map, "the effect");
    f.raw("note");
    // For the library, which reads them itself.
    f.raw("id");
    f.raw("name");
    if let Some(version) = f.number("version", ANY) {
        if version != 1.0 {
            f.error("version", "this game reads version 1 only");
        }
    }
    let description = match f.text("description") {
        Some(text) if !text.trim().is_empty() => text.to_owned(),
        Some(_) => {
            f.error("description", "is empty; say in a few words what it shows");
            String::new()
        }
        None => {
            if !f.has("description") {
                f.missing("description", "a few words that say what the effect shows");
            }
            String::new()
        }
    };
    let length = match f.seconds("length", Limit::Error(0.05, LONGEST)) {
        Some(length) => length,
        None => {
            if !f.has("length") {
                f.missing("length", "the seconds that the effect lasts");
            }
            f64::from(LONGEST)
        }
    };
    let looping = f.flag("loop", false);
    let fade_out = f
        .seconds("fade_out", Limit::Clamp(0.0, 10.0))
        .unwrap_or(0.3);
    let points = points(&mut f);
    let shared = Shared {
        points: &points,
        pictures,
    };
    let mut variables = crate::variables::declared(&mut f);
    // In the order they are written in: as a name in quotes, each is in the
    // file first where it is declared.
    variables.sort_by_key(|variable| text.find(&format!("\"{}\"", variable.name)));
    let settled = crate::variables::settled(&variables, settings, &mut problems);
    // The layers with what the variables are in the place of their names.
    let written = f.raw("layers");
    let filled =
        written.map(|layers| crate::variables::filled(layers, &variables, &settled, &mut problems));
    let mut layers = Vec::new();
    match filled.as_ref() {
        None => f.missing("layers", "a list of layers"),
        Some(Value::Array(list)) if !list.is_empty() => {
            let mut names: Vec<&str> = Vec::new();
            for (index, value) in list.iter().enumerate() {
                let (layer, found) = layer(value, index, length, &names, &shared);
                problems.errors.extend(found.errors);
                problems.warnings.extend(found.warnings);
                if let Some(name) = value.get("name").and_then(Value::as_str) {
                    names.push(name);
                }
                layers.extend(layer);
            }
        }
        Some(other) => {
            let found = describe(other);
            f.error(
                "layers",
                format!("expected a list of at least one layer, found {found}"),
            );
        }
    }
    let found = f.finish();
    // Those of the effect before those of its layers.
    problems.errors.splice(0..0, found.errors);
    problems.warnings.splice(0..0, found.warnings);
    if !problems.errors.is_empty() {
        return (None, problems);
    }
    let effect = Effect {
        description,
        length,
        looping,
        fade_out,
        points,
        variables,
        layers,
    };
    (Some(effect), problems)
}

/// The points that the effect declares; `origin` needs no declaring.
fn points(f: &mut Fields) -> Vec<String> {
    let mut points: Vec<String> = Vec::new();
    let Some(value) = f.raw("points") else {
        return points;
    };
    let Some(list) = value.as_array() else {
        let found = describe(value);
        f.error(
            "points",
            format!("expected a list of names like [\"target\"], found {found}"),
        );
        return points;
    };
    for entry in list {
        match entry.as_str() {
            Some("origin") => {}
            Some(name) if name.trim().is_empty() => f.error("points", "a point has no name"),
            Some(name) if points.iter().any(|known| known == name) => {
                f.error("points", format!("the point \"{name}\" is there twice"));
            }
            Some(name) => points.push(name.to_owned()),
            None => {
                let found = describe(entry);
                f.error(
                    "points",
                    format!("expected a name in quotes, found {found}"),
                );
            }
        }
    }
    points
}

fn layer(
    value: &Value,
    index: usize,
    effect_length: f64,
    names: &[&str],
    shared: &Shared,
) -> (Option<Layer>, Problems) {
    let place = format!("layer {}", index + 1);
    let Some(map) = value.as_object() else {
        let mut problems = Problems::default();
        problems.errors.push(format!(
            "{place}: expected an object {{ ... }}, found {}",
            describe(value)
        ));
        return (None, problems);
    };
    let mut f = Fields::new(map, place);
    let name = match f.text("name") {
        Some(name) if !name.trim().is_empty() => {
            f.rename(format!("layer \"{name}\""));
            if names.contains(&name) {
                f.error("name", "another layer has this name; each needs its own");
            }
            name.to_owned()
        }
        Some(_) => {
            f.error("name", "is empty");
            String::new()
        }
        None => {
            if !f.has("name") {
                f.missing("name", "a name of its own, to tell the layers apart");
            }
            String::new()
        }
    };
    f.raw("note");
    let enabled = f.flag("enabled", true);
    let start = f.seconds("start", Limit::Error(0.0, f32::MAX));
    let start = start.unwrap_or(0.0);
    let given = f.seconds("length", Limit::Error(0.01, f32::MAX));
    let length = given.unwrap_or(effect_length - start);
    // A hundredth of a second of slack for numbers that do not add up exactly.
    if start >= effect_length {
        f.error(
            "start",
            format!("the layer starts at {start} s, but the effect ends at {effect_length} s"),
        );
    } else if start + length > effect_length + 0.01 {
        f.error(
            "length",
            format!(
                "the layer ends at {} s, after the end of the effect at {effect_length} s; \
                 shorten it or make the effect longer",
                start + length
            ),
        );
    }
    let kind = match f.text("kind") {
        Some("particles") => Some(LayerKind::Particles(particles(&mut f, shared))),
        Some("surface") => Some(LayerKind::Surface(surface(&mut f, shared))),
        Some("ribbon") => Some(LayerKind::Ribbon(ribbon(&mut f, shared))),
        Some("light") => Some(LayerKind::Light(light(&mut f, shared))),
        Some("shake") => Some(LayerKind::Shake(shake(&mut f, shared))),
        Some("dim") => Some(LayerKind::Dim(dim(&mut f, shared))),
        Some("flash") => Some(LayerKind::Flash(flash(&mut f, shared))),
        Some("plume") => Some(LayerKind::Plume(plume(&mut f, shared))),
        Some("sound") => Some(LayerKind::Sound(sound(&mut f, shared))),
        Some(other) => {
            f.error("kind", unknown("kind", other, &KINDS));
            None
        }
        None => {
            if !f.has("kind") {
                f.missing("kind", &format!("one of: {}", KINDS.join(", ")));
            }
            None
        }
    };
    let Some(kind) = kind else {
        // Without a kind, nothing can be said about the other fields.
        return (None, f.give_up());
    };
    let layer = Layer {
        name,
        start,
        length: length.min(effect_length - start).max(0.01),
        enabled,
        kind,
    };
    (Some(layer), f.finish())
}

/// A point by its name: its number.
fn point(f: &mut Fields, field: &'static str, shared: &Shared) -> Option<usize> {
    let name = f.text(field)?;
    if name == "origin" {
        return Some(0);
    }
    let found = shared.points.iter().position(|known| known == name);
    if found.is_none() {
        let mut known = vec!["origin"];
        known.extend(shared.points.iter().map(String::as_str));
        let message = unknown("point", name, &known);
        f.error(
            field,
            format!("{message} (a point must be listed in \"points\" of the effect)"),
        );
    }
    found.map(|index| index + 1)
}

fn placement(f: &mut Fields, shared: &Shared) -> Placement {
    Placement {
        at: point(f, "at", shared).unwrap_or(0),
        offset: f.curve("offset", [0.0; 3], ANY),
        upright: f.flag("upright", false),
    }
}

fn picture(f: &mut Fields, field: &'static str, shared: &Shared) -> Option<String> {
    let name = f.text(field)?;
    if name.contains(['.', '/', '\\']) {
        f.error(
            field,
            format!("\"{name}\": give the name of the file without folder and without \".png\""),
        );
        return None;
    }
    if let Some(pictures) = shared.pictures {
        if !pictures.contains(name) {
            let known: Vec<&str> = pictures.iter().map(String::as_str).collect();
            f.error(field, unknown("picture", name, &known));
            return None;
        }
    }
    Some(name.to_owned())
}

/// A colour over time: red, green and blue from 0 to `most`, the fourth number
/// from 0 to 1.
fn color(f: &mut Fields, field: &'static str, default: [f32; 4], most: f32) -> Curve<[f32; 4]> {
    let mut curve = f.curve(field, default, ANY);
    let sound = |[r, g, b, a]: [f32; 4]| {
        let light = |n: f32| n.clamp(0.0, most);
        [light(r), light(g), light(b), a.clamp(0.0, 1.0)]
    };
    if curve.keys().any(|key| sound(key.value) != key.value) {
        f.warn(
            field,
            format!(
                "red, green and blue must be from 0 to {most} and the fourth number from 0 to 1; \
                 the nearest allowed numbers are used"
            ),
        );
        curve.change(sound);
    }
    curve
}

fn look(f: &mut Fields, shared: &Shared) -> Look {
    let pair = |f: &mut Fields, field: &'static str, default: f32| -> [f32; 2] {
        f.list(field, Limit::Error(-1000.0, 1000.0))
            .unwrap_or([default; 2])
    };
    let picture = picture(f, "picture", shared);
    let mask = picture_of_mask(f, shared);
    for field in ["uv_scale", "uv_offset", "uv_scroll"] {
        if f.has(field) && !f.has("picture") {
            f.error(field, "does nothing without a \"picture\"");
        }
    }
    for field in ["mask_scale", "mask_offset", "mask_scroll"] {
        if f.has(field) && !f.has("mask") {
            f.error(field, "does nothing without a \"mask\"");
        }
    }
    if f.has("dissolve") && !f.has("picture") && !f.has("mask") {
        f.warn(
            "dissolve",
            "without a \"picture\" or a \"mask\" the whole surface goes at once, half way; \
             give it a noise as \"mask\" to be eaten along",
        );
    }
    Look {
        picture,
        uv_scale: pair(f, "uv_scale", 1.0),
        uv_offset: pair(f, "uv_offset", 0.0),
        uv_scroll: pair(f, "uv_scroll", 0.0),
        mask,
        mask_scale: pair(f, "mask_scale", 1.0),
        mask_offset: pair(f, "mask_offset", 0.0),
        mask_scroll: pair(f, "mask_scroll", 0.0),
        dissolve: f.curve("dissolve", 0.0, Limit::Clamp(0.0, 1.0)),
        dissolve_edge: f.curve("dissolve_edge", 0.1, Limit::Clamp(0.0, 1.0)),
        dissolve_glow: f.curve("dissolve_glow", 0.0, Limit::Clamp(0.0, 50.0)),
        color: color(f, "color", [1.0; 4], 1000.0),
        brightness: f.curve("brightness", 1.0, Limit::Clamp(0.0, 1000.0)),
        alpha: f.curve("alpha", 1.0, Limit::Clamp(0.0, 1.0)),
        blend: f.choice("blend", &BLENDS).unwrap_or(EffectBlend::Additive),
        rim: f.curve("rim", 0.0, Limit::Clamp(-16.0, 16.0)),
        fade_u: f.curve("fade_u", [0.0; 2], Limit::Clamp(0.0, 1.0)),
        fade_v: f.curve("fade_v", [0.0; 2], Limit::Clamp(0.0, 1.0)),
        softness: f.number_or("softness", 0.0, Limit::Clamp(0.0, 100.0)),
        distort: f.curve("distort", 0.0, Limit::Clamp(-2.0, 2.0)),
    }
}

fn picture_of_mask(f: &mut Fields, shared: &Shared) -> Option<String> {
    picture(f, "mask", shared)
}

fn surface(f: &mut Fields, shared: &Shared) -> SurfaceLayer {
    let place = placement(f, shared);
    let name = match f.text("shape") {
        Some(name) if SHAPES.contains(&name) => name,
        Some(other) => {
            f.error("shape", unknown("shape", other, &SHAPES));
            "quad"
        }
        None => {
            if !f.has("shape") {
                f.missing("shape", &format!("one of: {}", SHAPES.join(", ")));
            }
            "quad"
        }
    };
    for (field, only) in [
        ("inner", "ring"),
        ("top", "tube"),
        ("to", "beam"),
        ("to_offset", "beam"),
    ] {
        if f.has(field) && name != only {
            f.error(field, format!("is only for the shape \"{only}\""));
        }
    }
    let shape = match name {
        "billboard" => Shape::Billboard,
        "beam" => Shape::Beam,
        "ring" => Shape::Ring {
            inner: f.curve("inner", 0.5, Limit::Clamp(0.0, 0.99)),
        },
        "sphere" => Shape::Sphere,
        "decal" => Shape::Decal,
        "dome" => Shape::Dome,
        "tube" => Shape::Tube {
            top: f.curve("top", 1.0, Limit::Clamp(0.0, 10.0)),
        },
        _ => Shape::Quad,
    };
    let to = if name == "beam" {
        let to = point(f, "to", shared);
        let offset = f.list("to_offset", ANY);
        if offset.is_some() && !f.has("to") {
            f.error("to_offset", "does nothing without \"to\"");
        }
        to.map(|to| (to, offset.unwrap_or([0.0; 3])))
    } else {
        None
    };
    if to.is_some() {
        for field in ["tilt", "turn", "spin"] {
            if f.has(field) {
                f.error(
                    field,
                    "does nothing on a beam that runs \"to\" a point: its direction is the line \
                     between the two",
                );
            }
        }
    }
    if name == "decal" {
        for field in ["rim", "softness", "distort"] {
            if f.has(field) {
                f.error(
                    field,
                    "does nothing on a decal, which is no surface of its own but a picture on \
                     what is there",
                );
            }
        }
    }
    if name == "billboard" && f.has("tilt") {
        f.error(
            "tilt",
            "does nothing on a billboard, which always faces the camera; \"turn\" and \"spin\" \
             turn it on the screen",
        );
    }
    SurfaceLayer {
        place,
        shape,
        to,
        tilt: f.curve("tilt", [0.0; 3], ANY),
        turn: f.curve("turn", 0.0, ANY),
        spin: f.number_or("spin", 0.0, ANY),
        size: f.curve("size", 1.0, Limit::Error(0.0, 1000.0)),
        scale: f.curve("scale", [1.0; 3], Limit::Error(-1000.0, 1000.0)),
        look: look(f, shared),
    }
}

fn ribbon(f: &mut Fields, shared: &Shared) -> RibbonLayer {
    let end = |f: &mut Fields, field: &'static str, offset: &'static str| {
        let at = point(f, field, shared);
        if at.is_none() && !f.has(field) {
            f.missing(
                field,
                "the name of the point at this side of the strip, like \"blade_base\"",
            );
        }
        (at.unwrap_or(0), f.list(offset, ANY).unwrap_or([0.0; 3]))
    };
    let from = end(f, "from", "from_offset");
    let to = end(f, "to", "to_offset");
    let part = f.list("part", Limit::Clamp(0.0, 1.0)).unwrap_or([0.0, 1.0]);
    if part[0] >= part[1] {
        f.error(
            "part",
            "the first number must be smaller than the second, like [0.9, 1]",
        );
    }
    RibbonLayer {
        from,
        to,
        part,
        trail: f.seconds("trail", Limit::Error(0.02, 5.0)).unwrap_or(0.25),
        look: look(f, shared),
    }
}

fn light(f: &mut Fields, shared: &Shared) -> LightLayer {
    LightLayer {
        place: placement(f, shared),
        color: color(f, "color", [1.0; 4], 1000.0),
        intensity: f.curve("intensity", 5.0, Limit::Clamp(0.0, 1000.0)),
        radius: f.curve("radius", 8.0, Limit::Clamp(0.0, 200.0)),
        size: f.number_or("size", 0.3, Limit::Clamp(0.01, 100.0)),
        flicker: f.number_or("flicker", 0.0, Limit::Clamp(0.0, 1.0)),
        flicker_speed: f.number_or("flicker_speed", 7.0, Limit::Clamp(0.0, 60.0)),
    }
}

fn shake(f: &mut Fields, shared: &Shared) -> ShakeLayer {
    let place = placement(f, shared);
    if !f.has("strength") && !f.has("turn") {
        f.missing(
            "strength",
            "the metres by which the camera is moved (0.05 is gentle, 0.4 is violent)",
        );
    }
    ShakeLayer {
        place,
        strength: f.curve("strength", 0.0, Limit::Clamp(0.0, 2.0)),
        turn: f.curve("turn", 0.0, Limit::Clamp(0.0, 15.0)),
        frequency: f.number_or("frequency", 20.0, Limit::Clamp(0.5, 60.0)),
        reach: f.number_or("reach", 30.0, Limit::Error(0.1, 10_000.0)),
    }
}

fn sound(f: &mut Fields, shared: &Shared) -> SoundLayer {
    let place = placement(f, shared);
    let name = match f.text("sound") {
        Some(name) if name.contains(['.', '/', '\\']) || name.trim().is_empty() => {
            f.error(
                "sound",
                format!(
                    "\"{name}\": give the name of the file without folder and without \".wav\""
                ),
            );
            String::new()
        }
        Some(name) => name.to_owned(),
        None => {
            if !f.has("sound") {
                f.missing(
                    "sound",
                    "the name of a file in assets/sounds, without \".wav\"",
                );
            }
            String::new()
        }
    };
    SoundLayer {
        place,
        sound: name,
        volume: f.curve("volume", 1.0, Limit::Clamp(0.0, 1.0)),
        reach: f.number_or("reach", 45.0, Limit::Error(0.1, 10_000.0)),
        looping: f.flag("loop", false),
    }
}

fn dim(f: &mut Fields, shared: &Shared) -> DimLayer {
    let place = placement(f, shared);
    if !f.has("amount") {
        f.missing(
            "amount",
            "how much of the light of the world is taken away, from 0 to 1 (0.5 is dusk, 0.8 is \
             nearly night)",
        );
    }
    DimLayer {
        place,
        amount: f.curve("amount", 0.0, Limit::Clamp(0.0, 1.0)),
        reach: f.number_or("reach", 60.0, Limit::Error(0.1, 10_000.0)),
    }
}

fn flash(f: &mut Fields, shared: &Shared) -> FlashLayer {
    let place = placement(f, shared);
    if !f.has("amount") {
        f.missing(
            "amount",
            "how much of the picture the flash fills, from 0 to 1 (0.3 is a glare, 1 is nothing \
             but its colour)",
        );
    }
    FlashLayer {
        place,
        // What the screen shows, not a brightness: more than 1 is no colour.
        color: color(f, "color", [1.0; 4], 1.0),
        amount: f.curve("amount", 0.0, Limit::Clamp(0.0, 1.0)),
        reach: f.number_or("reach", 60.0, Limit::Error(0.1, 10_000.0)),
    }
}

fn plume(f: &mut Fields, shared: &Shared) -> PlumeLayer {
    let place = placement(f, shared);
    let name = match f.text("form") {
        Some(name) if FORMS.contains(&name) => name,
        Some(other) => {
            f.error("form", unknown("form", other, &FORMS));
            "ball"
        }
        None => {
            if !f.has("form") {
                f.missing("form", &format!("one of: {}", FORMS.join(", ")));
            }
            "ball"
        }
    };
    let metres = Limit::Error(0.0, 1000.0);
    let only_mushroom = [
        "cap_height",
        "cap_radius",
        "cap_thickness",
        "stem",
        "foot",
        "foot_thickness",
        "collar_height",
        "collar_radius",
    ];
    let shape = if name == "mushroom" {
        if f.has("radius") {
            f.error(
                "radius",
                "is only for the form \"ball\"; a mushroom has \"cap_radius\"",
            );
        }
        for (field, what) in [
            ("cap_height", "how high the middle of the cap is, in metres"),
            (
                "cap_radius",
                "how far the cap reaches from the axis, in metres",
            ),
        ] {
            if !f.has(field) {
                f.missing(field, what);
            }
        }
        PlumeShape::Mushroom {
            cap_height: f.curve("cap_height", 10.0, metres),
            cap_radius: f.curve("cap_radius", 5.0, metres),
            cap_thickness: f.curve("cap_thickness", 2.0, metres),
            stem: f.curve("stem", 1.5, metres),
            foot: f.curve("foot", 0.0, metres),
            foot_thickness: f.curve("foot_thickness", 0.0, metres),
            collar_height: f.curve("collar_height", 0.0, metres),
            collar_radius: f.curve("collar_radius", 0.0, metres),
        }
    } else {
        for field in only_mushroom {
            if f.has(field) {
                f.error(field, "is only for the form \"mushroom\"");
            }
        }
        PlumeShape::Ball {
            radius: f.curve("radius", 1.0, metres),
        }
    };
    PlumeLayer {
        place,
        tilt: f.list("tilt", ANY).unwrap_or([0.0; 3]),
        size: f.curve("size", 1.0, Limit::Error(0.0, 1000.0)),
        shape,
        // What is seen in white light, not a brightness.
        color: color(f, "color", [0.35, 0.35, 0.36, 1.0], 1.0),
        density: f.curve("density", 1.0, Limit::Clamp(0.0, 20.0)),
        alpha: f.curve("alpha", 1.0, Limit::Clamp(0.0, 1.0)),
        rough: f.curve("rough", 0.35, Limit::Clamp(0.0, 100.0)),
        lumps: f.curve("lumps", 1.0, Limit::Clamp(0.05, 200.0)),
        fizzle: f.curve("fizzle", 0.0, Limit::Clamp(0.0, 1.0)),
        fire: color(f, "fire", [8.0, 2.5, 0.5, 1.0], 1000.0),
        heat: f.curve("heat", 0.0, Limit::Clamp(0.0, 1.0)),
        roll: f.curve("roll", 0.0, ANY),
        roll_speed: f.number_or("roll_speed", 0.0, ANY),
        rise: f.curve("rise", 0.0, ANY),
        rise_speed: f.number_or("rise_speed", 0.0, ANY),
    }
}

fn particles(f: &mut Fields, shared: &Shared) -> ParticlesLayer {
    let place = placement(f, shared);
    let tilt = f.list("tilt", ANY).unwrap_or([0.0; 3]);
    let area_scale = f.curve("area_scale", 1.0, Limit::Clamp(0.0, 1000.0));
    let burst = match f.raw("burst") {
        None => None,
        Some(value) => match value.as_u64().filter(|count| *count > 0) {
            Some(count) if count > u64::from(MOST_IN_A_BURST) => {
                f.warn(
                    "burst",
                    format!("{count} is more than {MOST_IN_A_BURST}; {MOST_IN_A_BURST} is used"),
                );
                Some(MOST_IN_A_BURST)
            }
            Some(count) => Some(count as u32),
            None => {
                let found = describe(value);
                f.error(
                    "burst",
                    format!("expected a whole number of particles, 1 or more, found {found}"),
                );
                None
            }
        },
    };
    let every = f.seconds("every", Limit::Error(0.02, f32::MAX));
    if f.has("every") && !f.has("burst") {
        f.error("every", "repeats the \"burst\", and there is none");
    }
    let rate = f
        .has("rate")
        .then(|| f.curve("rate", 0.0, Limit::Clamp(0.0, 2000.0)));
    if !f.has("burst") && !f.has("rate") {
        f.missing(
            "burst",
            "\"burst\" (so many particles at once) or \"rate\" (so many in a second), or both",
        );
    }
    let style = match f.raw("style") {
        None => ParticleStyle::default(),
        Some(Value::Object(map)) => {
            let mut inner = Fields::new(map, format!("{}, style", f.place()));
            let style = style(&mut inner);
            let found = inner.finish();
            f.problems.errors.extend(found.errors);
            f.problems.warnings.extend(found.warnings);
            style
        }
        Some(other) => {
            let found = describe(other);
            f.error(
                "style",
                format!("expected an object like {{\"preset\": \"sparks\"}}, found {found}"),
            );
            ParticleStyle::default()
        }
    };
    let fastest = rate.as_ref().map_or(0.0, |rate| rate.extent().1);
    let children = style.child.as_ref();
    // Each may leave some behind that live on after it.
    let with_children = 1.0
        + children.map_or(0.0, |child| {
            child.count as f32 * (child.style.life.end / style.life.end).min(1.0)
        });
    let alive = (fastest * style.life.end + burst.unwrap_or(0) as f32) * with_children;
    if alive > MANY_PARTICLES {
        f.warn(
            "style",
            format!(
                "about {alive:.0} particles of this layer are alive at once; the engine shows \
                 16384 in all, and a few thousand is plenty for a large explosion"
            ),
        );
    }
    ParticlesLayer {
        place,
        tilt,
        area_scale,
        style: ParticleStyle {
            // The layer emits; the engine's own emitters are not used.
            rate: 0.0,
            started: false,
            ..style
        },
        burst,
        every,
        rate,
    }
}

/// A number, or the least and the most of it.
fn range(f: &mut Fields, field: &'static str, low: f32, high: f32) -> Option<Range<f32>> {
    let value = f.raw(field)?;
    let found = match number(value) {
        Some(n) => Some(n..n),
        None => <[f32; 2]>::read(value).map(|[least, most]| least..most),
    };
    let Some(found) = found else {
        let found = describe(value);
        f.error(
            field,
            format!("expected a number, or the least and the most like [0.5, 1.5], found {found}"),
        );
        return None;
    };
    if found.start > found.end {
        f.error(field, "the first number must not be larger than the second");
        return None;
    }
    if found.start < low || found.end > high {
        f.error(
            field,
            format!(
                "must be from {low} to {high}, found {} and {}",
                found.start, found.end
            ),
        );
        return None;
    }
    Some(found)
}

fn style(f: &mut Fields) -> ParticleStyle {
    style_of(f, 0)
}

/// `deep`: 0 for the style of a layer, 1 for what comes of its particles.
fn style_of(f: &mut Fields, deep: u32) -> ParticleStyle {
    let tint = f.list::<3>("tint", Limit::Clamp(0.0, 100.0));
    let preset = match f.text("preset") {
        Some(name) if PRESETS.contains(&name) => name,
        Some(other) => {
            f.error("preset", unknown("preset", other, &PRESETS));
            "default"
        }
        None => "default",
    };
    if tint.is_some() && preset != "magic" {
        f.error(
            "tint",
            "is only for the preset \"magic\"; give \"color\" instead",
        );
    }
    let mut style = match preset {
        "smoke" => ParticleStyle::smoke(),
        "fire" => ParticleStyle::fire(),
        "dust" => ParticleStyle::dust(),
        "sparks" => ParticleStyle::sparks(),
        "magic" => {
            let [r, g, b] = tint.unwrap_or([1.0; 3]);
            ParticleStyle::magic(Color::linear(r, g, b))
        }
        _ => ParticleStyle::default(),
    };
    if let Some(sprite) = f.choice("sprite", &SPRITES) {
        style.sprite = sprite;
    }
    if let Some(blend) = f.choice("blend", &BLENDS) {
        style.blend = blend;
    }
    if let Some(life) = range(f, "life", 0.01, LONGEST) {
        style.life = life;
    }
    if let Some(area) = area(f) {
        style.area = area;
    }
    if let Some(direction) = f.list::<3>("direction", ANY) {
        if direction == [0.0; 3] {
            f.error("direction", "must not be [0, 0, 0]; up is [0, 1, 0]");
        }
        style.direction = Vec3::from_array(direction);
    }
    let set = |f: &mut Fields, field: &'static str, limit: Limit, to: &mut f32| {
        if let Some(value) = f.number(field, limit) {
            *to = value;
        }
    };
    set(f, "spread", Limit::Clamp(0.0, 180.0), &mut style.spread);
    set(
        f,
        "gravity",
        Limit::Error(-1000.0, 1000.0),
        &mut style.gravity,
    );
    set(f, "drag", Limit::Clamp(0.0, 100.0), &mut style.drag);
    set(
        f,
        "turbulence",
        Limit::Clamp(0.0, 100.0),
        &mut style.turbulence,
    );
    set(f, "gather", Limit::Clamp(0.0, 1.0), &mut style.gather);
    set(f, "fade_in", Limit::Clamp(0.0, 1.0), &mut style.fade_in);
    set(f, "lit", Limit::Clamp(0.0, 1.0), &mut style.lit);
    set(f, "stretch", Limit::Clamp(0.0, 10.0), &mut style.stretch);
    set(f, "softness", Limit::Clamp(0.0, 100.0), &mut style.softness);
    // The file has degrees, the engine radians.
    if let Some(swirl) = f.number("swirl", Limit::Error(-5000.0, 5000.0)) {
        style.swirl = swirl.to_radians();
    }
    if let Some(spin) = f.number("spin", Limit::Clamp(0.0, 50_000.0)) {
        style.spin = spin.to_radians();
    }
    if let Some(speed) = range(f, "speed", 0.0, 1000.0) {
        style.speed = speed;
    }
    if let Some(radial) = range(f, "radial", -1000.0, 1000.0) {
        style.radial = radial;
    }
    if let Some(wind) = f.list::<3>("wind", Limit::Error(-1000.0, 1000.0)) {
        style.wind = Vec3::from_array(wind);
    }
    if let Some(value) = f.raw("size") {
        let limit = Limit::Error(0.0, 1000.0);
        match number(value) {
            Some(_) => {
                if let Some(size) = f.number("size", limit) {
                    style.size = [size; 2];
                }
            }
            None => {
                if let Some(size) = f.list::<2>("size", limit) {
                    style.size = size;
                }
            }
        }
    }
    match f.raw("size_middle") {
        None => {}
        Some(Value::Null) => style.size_middle = None,
        Some(_) => {
            if let Some(size) = f.number("size_middle", Limit::Error(0.0, 1000.0)) {
                style.size_middle = Some(size);
            }
        }
    }
    if let Some(colors) = colors(f) {
        style.color = colors;
    }
    match f.raw("floor") {
        None => {}
        Some(Value::Null) => style.floor = None,
        Some(_) => style.floor = f.number("floor", Limit::Error(-1000.0, 1000.0)),
    }
    if f.has("bounce") && style.floor.is_none() {
        f.error("bounce", "does nothing without a \"floor\" to come down on");
    }
    set(f, "bounce", Limit::Clamp(0.0, 0.95), &mut style.bounce);
    let at = f.choice("then_at", &CHILD_AT);
    let count = f.number("then_count", Limit::Error(1.0, MOST_CHILDREN));
    match f.raw("then") {
        None => {
            for field in ["then_at", "then_count"] {
                if f.has(field) {
                    f.error(
                        field,
                        "does nothing without \"then\", the style of what comes of each particle",
                    );
                }
            }
        }
        Some(Value::Object(map)) => {
            let mut inner = Fields::new(map, format!("{}, then", f.place()));
            let child = style_of(&mut inner, deep + 1);
            let found = inner.finish();
            f.problems.errors.extend(found.errors);
            f.problems.warnings.extend(found.warnings);
            let at = at.unwrap_or_default();
            if at == ChildAt::Landing && style.floor.is_none() {
                f.error("then_at", "\"landing\" needs a \"floor\" to land on");
            }
            if deep >= 1 {
                f.error(
                    "then",
                    "what comes of a particle cannot leave particles behind itself",
                );
            }
            style.child = Some(ParticleChild {
                style: Arc::new(ParticleStyle {
                    rate: 0.0,
                    started: false,
                    ..child
                }),
                count: count.unwrap_or(1.0).round() as u32,
                at,
            });
        }
        Some(other) => {
            let found = describe(other);
            f.error(
                "then",
                format!("expected a style like {{\"preset\": \"dust\"}}, found {found}"),
            );
        }
    }
    style
}

fn area(f: &mut Fields) -> Option<SpawnArea> {
    let value = f.raw("area")?;
    if value.as_str() == Some("point") {
        return Some(SpawnArea::Point);
    }
    let single = value.as_object().filter(|map| map.len() == 1);
    let found = single
        .and_then(|map| map.iter().next())
        .and_then(|(name, radius)| {
            let radius = number(radius).filter(|radius| (0.0..=1000.0).contains(radius))?;
            Some(match name.as_str() {
                "ball" => SpawnArea::Ball(radius),
                "disc" => SpawnArea::Disc(radius),
                "ring" => SpawnArea::Ring(radius),
                "gate" => SpawnArea::Gate(radius),
                "shell" => SpawnArea::Shell(radius),
                _ => return None,
            })
        });
    if found.is_none() {
        let found = describe(value);
        f.error(
            "area",
            format!(
                "expected \"point\", or a shape with its radius in metres (0 to 1000) like \
                 {{\"shell\": 1.5}}, found {found}; the shapes are: {}",
                AREAS.join(", ")
            ),
        );
    }
    found
}

/// The colours of a particle at the beginning, the middle and the end.
fn colors(f: &mut Fields) -> Option<[Color; 3]> {
    let value = f.raw("color")?;
    let read = |value: &Value| -> Option<[[f32; 4]; 3]> {
        let [first, middle, last] = value.as_array()?.as_slice() else {
            return None;
        };
        Some([
            <[f32; 4]>::read(first)?,
            <[f32; 4]>::read(middle)?,
            <[f32; 4]>::read(last)?,
        ])
    };
    let Some(found) = read(value) else {
        let found = describe(value);
        f.error(
            "color",
            format!(
                "expected three colours, for the beginning, the middle and the end of a \
                 particle's life, like [[8, 4, 1, 1], [4, 1, 0.2, 0.8], [1, 0.1, 0, 0]], \
                 found {found}"
            ),
        );
        return None;
    };
    let sound = |[r, g, b, a]: [f32; 4]| {
        let light = |n: f32| n.clamp(0.0, 10_000.0);
        [light(r), light(g), light(b), a.clamp(0.0, 1.0)]
    };
    if found.iter().any(|color| sound(*color) != *color) {
        f.warn(
            "color",
            "red, green and blue must be 0 or more and the fourth number from 0 to 1; the \
             nearest allowed numbers are used",
        );
    }
    if found[2][3] > 0.0 {
        f.warn(
            "color",
            "the last colour does not end with 0 as its fourth number: the particles will \
             vanish all at once and not fade",
        );
    }
    Some(found.map(|color| {
        let [r, g, b, a] = sound(color);
        Color { r, g, b, a }
    }))
}
