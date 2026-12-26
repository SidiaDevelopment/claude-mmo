//! What there is to say about an effect, in words: for the panel at the right.
//! Nothing here can be changed; effects are written as files.

use engine::{EffectBlend, ParticleBlend, SpawnArea};
use vfx::{Curve, Effect, Layer, LayerKind, Look, Piece, Placement, PlumeShape, Shape};

/// A number without needless digits.
pub fn number(value: f64) -> String {
    if !value.is_finite() {
        return "?".into();
    }
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

/// A curve of one number: the number, or from what to what it goes.
pub fn range(curve: &Curve<f32>) -> String {
    if curve.is_constant() {
        return number(f64::from(curve.at(0.0)));
    }
    let values = (0..=64).map(|step| curve.at(step as f32 / 64.0));
    let (low, high) = values.fold((f32::MAX, f32::MIN), |(low, high), value| {
        (low.min(value), high.max(value))
    });
    let (first, last) = (curve.at(0.0), curve.at(1.0));
    let ends = format!("{} to {}", number(first.into()), number(last.into()));
    // In between it may go beyond both ends.
    let beyond = |value: f32| (value - first).abs() > 0.005 && (value - last).abs() > 0.005;
    match (beyond(low), beyond(high)) {
        (false, false) => ends,
        (false, true) => format!("{ends}, up to {}", number(high.into())),
        (true, false) => format!("{ends}, down to {}", number(low.into())),
        (true, true) => format!(
            "{ends}, between {} and {}",
            number(low.into()),
            number(high.into())
        ),
    }
}

fn numbers<const N: usize>(values: [f32; N]) -> String {
    let all: Vec<String> = values.iter().map(|value| number((*value).into())).collect();
    all.join(", ")
}

/// A curve of several numbers: at the start, and at the end if it changes.
fn several<const N: usize>(curve: &Curve<[f32; N]>) -> String
where
    [f32; N]: Piece,
{
    if curve.is_constant() {
        numbers(curve.at(0.0))
    } else {
        format!("{} to {}", numbers(curve.at(0.0)), numbers(curve.at(1.0)))
    }
}

fn place(effect: &Effect, place: &Placement) -> String {
    let mut text = effect.point_name(place.at).to_owned();
    let offset = &place.offset;
    if !offset.is_constant() || offset.at(0.0) != [0.0; 3] {
        text += &format!(", moved by {}", several(offset));
    }
    if place.upright {
        text += ", upright";
    }
    text
}

fn end(effect: &Effect, (point, offset): (usize, [f32; 3])) -> String {
    let name = effect.point_name(point);
    if offset == [0.0; 3] {
        name.to_owned()
    } else {
        format!("{name} + {}", numbers(offset))
    }
}

fn look(look: &Look, facts: &mut Vec<(&'static str, String)>) {
    let picture = look.picture.as_deref().unwrap_or("none (white)");
    facts.push(("Picture", picture.to_owned()));
    if let Some(mask) = &look.mask {
        facts.push(("Mask", mask.clone()));
    }
    facts.push(("Colour", several(&look.color)));
    let constant_one = |curve: &Curve<f32>| curve.is_constant() && curve.at(0.0) == 1.0;
    let constant_zero = |curve: &Curve<f32>| curve.is_constant() && curve.at(0.0) == 0.0;
    if !constant_one(&look.brightness) {
        facts.push(("Brightness", range(&look.brightness)));
    }
    if !constant_one(&look.alpha) {
        facts.push(("Alpha", range(&look.alpha)));
    }
    let blend = match look.blend {
        EffectBlend::Additive => "adds light",
        EffectBlend::Alpha => "covers what is behind",
    };
    facts.push(("Blend", blend.to_owned()));
    if !constant_zero(&look.dissolve) {
        facts.push(("Dissolve", range(&look.dissolve)));
    }
    if !constant_zero(&look.rim) {
        facts.push(("Rim", range(&look.rim)));
    }
    if !constant_zero(&look.distort) {
        facts.push(("Bends by", format!("{} m", range(&look.distort))));
    }
    if look.uv_scroll != [0.0; 2] {
        let scroll = numbers(look.uv_scroll);
        facts.push(("Scrolls", format!("{scroll} pictures a second")));
    }
}

/// The main numbers of a layer, as pairs of a name and a value.
pub fn layer(effect: &Effect, layer: &Layer) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    let from = number(layer.start);
    let to = number(layer.start + layer.length);
    let length = number(layer.length);
    facts.push(("Time", format!("{from} s to {to} s ({length} s)")));
    if !layer.enabled {
        facts.push((
            "Switched off",
            "the file says \"enabled\": false".to_owned(),
        ));
    }
    match &layer.kind {
        LayerKind::Particles(particles) => {
            facts.push(("At", place(effect, &particles.place)));
            if let Some(burst) = particles.burst {
                let again = match particles.every {
                    Some(every) => format!(", again every {} s", number(every)),
                    None => String::new(),
                };
                facts.push(("Burst", format!("{burst} at once{again}")));
            }
            if let Some(rate) = &particles.rate {
                facts.push(("Rate", format!("{} a second", range(rate))));
            }
            let style = &particles.style;
            let sprite = format!("{:?}", style.sprite).to_lowercase();
            let blend = match style.blend {
                ParticleBlend::Additive => "adds light",
                ParticleBlend::Alpha => "covers what is behind",
            };
            facts.push(("Sprite", format!("{sprite}, {blend}")));
            let life = format!(
                "{} to {} s",
                number(style.life.start.into()),
                number(style.life.end.into())
            );
            facts.push(("Life", life));
            let area = match style.area {
                SpawnArea::Point => "a point".to_owned(),
                SpawnArea::Ball(radius) => format!("a ball of {} m", number(radius.into())),
                SpawnArea::Disc(radius) => format!("a disc of {} m", number(radius.into())),
                SpawnArea::Ring(radius) => format!("a ring of {} m", number(radius.into())),
                SpawnArea::Gate(radius) => {
                    format!("a standing ring of {} m", number(radius.into()))
                }
                SpawnArea::Shell(radius) => format!("a shell of {} m", number(radius.into())),
            };
            facts.push(("Begin in", area));
            let speed = format!(
                "{} to {} m/s",
                number(style.speed.start.into()),
                number(style.speed.end.into())
            );
            facts.push(("Speed", speed));
            facts.push((
                "Size",
                format!("{} m", numbers(style.size).replace(", ", " to ")),
            ));
        }
        LayerKind::Surface(surface) => {
            let shape = match &surface.shape {
                Shape::Quad => "quad (flat on the ground)".to_owned(),
                Shape::Billboard => "billboard (faces the camera)".to_owned(),
                Shape::Beam => "beam".to_owned(),
                Shape::Ring { inner } => format!("ring, inner edge at {}", range(inner)),
                Shape::Sphere => "sphere".to_owned(),
                Shape::Dome => "dome".to_owned(),
                Shape::Decal => "decal (laid on the ground)".to_owned(),
                Shape::Tube { top } => format!("tube, top {}", range(top)),
            };
            facts.push(("Shape", shape));
            facts.push(("At", place(effect, &surface.place)));
            if let Some(to) = surface.to {
                facts.push(("To", end(effect, to)));
            }
            facts.push(("Size", format!("{} m", range(&surface.size))));
            if surface.spin != 0.0 {
                let spin = number(surface.spin.into());
                facts.push(("Spins", format!("{spin} degrees a second")));
            }
            look(&surface.look, &mut facts);
        }
        LayerKind::Ribbon(ribbon) => {
            facts.push(("From", end(effect, ribbon.from)));
            facts.push(("To", end(effect, ribbon.to)));
            if ribbon.part != [0.0, 1.0] {
                facts.push(("Part", numbers(ribbon.part).replace(", ", " to ")));
            }
            facts.push(("Trail", format!("{} s", number(ribbon.trail))));
            look(&ribbon.look, &mut facts);
        }
        LayerKind::Light(light) => {
            facts.push(("At", place(effect, &light.place)));
            facts.push(("Colour", several(&light.color)));
            facts.push(("Intensity", range(&light.intensity)));
            facts.push(("Radius", format!("{} m", range(&light.radius))));
            if light.flicker > 0.0 {
                facts.push(("Flicker", number(light.flicker.into())));
            }
        }
        LayerKind::Shake(shake) => {
            facts.push(("At", place(effect, &shake.place)));
            facts.push(("Moves by", format!("{} m", range(&shake.strength))));
            facts.push(("Turns by", format!("{} degrees", range(&shake.turn))));
            let often = number(shake.frequency.into());
            facts.push(("How often", format!("{often} times a second")));
            facts.push(("Felt within", format!("{} m", number(shake.reach.into()))));
        }
        LayerKind::Dim(dim) => {
            facts.push(("At", place(effect, &dim.place)));
            facts.push(("Darkens by", range(&dim.amount)));
            facts.push(("Seen within", format!("{} m", number(dim.reach.into()))));
        }
        LayerKind::Flash(flash) => {
            facts.push(("At", place(effect, &flash.place)));
            facts.push(("Colour", several(&flash.color)));
            facts.push(("Fills the picture by", range(&flash.amount)));
            facts.push(("Seen within", format!("{} m", number(flash.reach.into()))));
        }
        LayerKind::Sound(sound) => {
            facts.push(("At", place(effect, &sound.place)));
            facts.push(("Sound", format!("{}.wav", sound.sound)));
            let how = if sound.looping { "goes on" } else { "once" };
            facts.push(("Played", how.to_owned()));
            facts.push(("Volume", range(&sound.volume)));
            facts.push(("Heard within", format!("{} m", number(sound.reach.into()))));
        }
        LayerKind::Plume(plume) => {
            facts.push(("At", place(effect, &plume.place)));
            match &plume.shape {
                PlumeShape::Ball { radius } => {
                    facts.push(("Form", "ball".to_owned()));
                    facts.push(("Radius", format!("{} m", range(radius))));
                }
                PlumeShape::Mushroom {
                    cap_height,
                    cap_radius,
                    stem,
                    foot,
                    ..
                } => {
                    facts.push(("Form", "mushroom".to_owned()));
                    facts.push(("Cap at", format!("{} m", range(cap_height))));
                    facts.push(("Cap radius", format!("{} m", range(cap_radius))));
                    facts.push(("Stem", format!("{} m", range(stem))));
                    facts.push(("Foot", format!("{} m", range(foot))));
                }
            }
            facts.push(("Colour", several(&plume.color)));
            facts.push(("Density", range(&plume.density)));
            facts.push(("Heat", range(&plume.heat)));
        }
        _ => {}
    }
    facts
}

/// A message of the library without the name of the file at its beginning,
/// which the panel already shows.
pub fn plain<'a>(message: &'a str, file: &str) -> &'a str {
    let rest = message
        .strip_prefix(file)
        .and_then(|rest| rest.strip_prefix(": "));
    rest.unwrap_or(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(text: &str) -> Effect {
        let (effect, problems) = Effect::parse(text, None);
        effect.unwrap_or_else(|| panic!("{:?}", problems.errors))
    }

    fn value<'a>(facts: &'a [(&'static str, String)], name: &str) -> &'a str {
        let found = facts.iter().find(|(known, _)| *known == name);
        &found.unwrap_or_else(|| panic!("no {name} in {facts:?}")).1
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(number(2.0), "2");
        assert_eq!(number(0.25), "0.25");
        assert_eq!(number(1.5), "1.5");
        assert_eq!(number(-0.001), "0");
        assert_eq!(number(f64::NAN), "?");
    }

    #[test]
    fn the_main_numbers_of_every_kind() {
        let effect = effect(
            r#"{"description": "a test", "length": 4, "points": ["target", "blade_base", "blade_tip"],
            "layers": [
              {"name": "circle", "kind": "surface", "shape": "ring", "at": "target",
               "offset": [0, 0.05, 0], "start": 1, "length": 2, "picture": "runes",
               "size": [[0, 1], [0.5, 8, "overshoot"], [1, 6]], "spin": 40},
              {"name": "sparks", "kind": "particles", "burst": 30, "every": 0.5,
               "rate": [[0, 10], [1, 90]], "style": {"preset": "sparks", "life": [0.2, 0.4]}},
              {"name": "trail", "kind": "ribbon", "from": "blade_base", "to": "blade_tip", "trail": 0.25},
              {"name": "lamp", "kind": "light", "intensity": 3, "radius": 6},
              {"name": "rumble", "kind": "shake", "strength": 0.2, "enabled": false},
              {"name": "dusk", "kind": "dim", "at": "target",
               "amount": [[0, 0], [0.5, 0.6], [1, 0]], "reach": 80},
              {"name": "white-out", "kind": "flash", "at": "target", "color": [1, 0.9, 0.8],
               "amount": [[0, 1], [1, 0]], "reach": 300}
            ]}"#,
        );
        let circle = layer(&effect, &effect.layers[0]);
        assert_eq!(value(&circle, "Time"), "1 s to 3 s (2 s)");
        assert_eq!(value(&circle, "At"), "target, moved by 0, 0.05, 0");
        assert!(
            value(&circle, "Size").starts_with("1 to 6, up to 8"),
            "{circle:?}"
        );
        assert_eq!(value(&circle, "Picture"), "runes");
        assert_eq!(value(&circle, "Spins"), "40 degrees a second");
        let sparks = layer(&effect, &effect.layers[1]);
        assert_eq!(value(&sparks, "Burst"), "30 at once, again every 0.5 s");
        assert_eq!(value(&sparks, "Rate"), "10 to 90 a second");
        assert_eq!(value(&sparks, "Life"), "0.2 to 0.4 s");
        assert_eq!(value(&sparks, "At"), "origin");
        let trail = layer(&effect, &effect.layers[2]);
        assert_eq!(value(&trail, "From"), "blade_base");
        assert_eq!(value(&trail, "Trail"), "0.25 s");
        let lamp = layer(&effect, &effect.layers[3]);
        assert_eq!(value(&lamp, "Radius"), "6 m");
        let rumble = layer(&effect, &effect.layers[4]);
        assert_eq!(value(&rumble, "Moves by"), "0.2 m");
        assert!(rumble.iter().any(|(name, _)| *name == "Switched off"));
        let dusk = layer(&effect, &effect.layers[5]);
        assert_eq!(value(&dusk, "At"), "target");
        assert!(value(&dusk, "Darkens by").contains("0.6"), "{dusk:?}");
        assert_eq!(value(&dusk, "Seen within"), "80 m");
        let white = layer(&effect, &effect.layers[6]);
        assert_eq!(value(&white, "At"), "target");
        assert!(value(&white, "Colour").contains("0.9"), "{white:?}");
        assert_eq!(value(&white, "Fills the picture by"), "1 to 0");
        assert_eq!(value(&white, "Seen within"), "300 m");
    }

    #[test]
    fn messages_lose_the_name_of_their_file() {
        assert_eq!(plain("fire.vfx: no layers", "fire.vfx"), "no layers");
        assert_eq!(
            plain("cannot read the folder", "fire.vfx"),
            "cannot read the folder"
        );
    }
}
