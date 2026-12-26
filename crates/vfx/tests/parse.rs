//! Reading `.vfx` files: what a sound file becomes, and what is said about
//! every kind of mistake.

use std::collections::BTreeSet;

use engine::{EffectBlend, ParticleBlend, ParticleSprite, SpawnArea, Vec3};
use vfx::{Effect, LayerKind, PlumeShape, Problems, Shape};

fn pictures() -> BTreeSet<String> {
    ["rune_circle_a", "noise_cloud", "beam", "slash"]
        .map(str::to_owned)
        .into()
}

fn parse(text: &str) -> (Option<Effect>, Problems) {
    Effect::parse(text, Some(&pictures()))
}

/// An effect of two seconds with the point `target` and these layers.
fn with_layers(layers: &str) -> (Option<Effect>, Problems) {
    parse(&format!(
        r#"{{"description": "a test", "length": 2, "points": ["target"], "layers": [{layers}]}}"#
    ))
}

/// The only error of a layer.
fn error_of(layer: &str) -> String {
    let (effect, problems) = with_layers(layer);
    assert!(effect.is_none(), "no error for {layer}");
    assert_eq!(problems.errors.len(), 1, "{:?}", problems.errors);
    problems.errors[0].clone()
}

/// The only warning of a layer that is otherwise sound.
fn warning_of(layer: &str) -> String {
    let (effect, problems) = with_layers(layer);
    assert!(effect.is_some(), "{:?}", problems.errors);
    assert_eq!(problems.warnings.len(), 1, "{:?}", problems.warnings);
    problems.warnings[0].clone()
}

fn file(name: &str) -> String {
    let path = format!("{}/tests/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_file_with_every_kind_of_layer_is_read() {
    let (effect, problems) = parse(&file("effects/all_kinds.vfx"));
    assert_eq!(problems, Problems::default());
    let effect = effect.unwrap();
    assert_eq!(effect.description, "Every kind of layer once");
    assert_eq!(
        (effect.length, effect.looping, effect.fade_out),
        (4.0, false, 0.5)
    );
    assert_eq!(effect.points, ["target"]);
    let kinds: Vec<&str> = effect.layers.iter().map(|l| l.kind.name()).collect();
    assert_eq!(
        kinds,
        [
            "surface",
            "surface",
            "surface",
            "surface",
            "particles",
            "particles",
            "particles",
            "light",
            "shake",
            "surface",
            "dim"
        ]
    );
    let names: BTreeSet<&str> = effect.pictures();
    assert_eq!(
        names,
        BTreeSet::from(["beam", "noise_cloud", "rune_circle_a"])
    );

    let circle = &effect.layers[0];
    assert_eq!(
        (circle.name.as_str(), circle.start, circle.length),
        ("circle", 0.5, 2.0)
    );
    let LayerKind::Surface(surface) = &circle.kind else {
        panic!()
    };
    assert_eq!(surface.shape, Shape::Quad);
    assert_eq!(surface.place.at, 1);
    assert_eq!(effect.point_name(surface.place.at), "target");
    assert_eq!(surface.place.offset.at(0.3), [0.0, 6.0, 0.0]);
    assert_eq!(surface.spin, 90.0);
    assert_eq!(surface.size.at(0.0), 1.0);
    assert!(surface.size.at(0.5) > 2.0, "eased out");
    assert_eq!(surface.look.picture.as_deref(), Some("rune_circle_a"));
    assert_eq!(surface.look.mask.as_deref(), Some("noise_cloud"));
    assert_eq!(surface.look.mask_scroll, [0.1, 0.25]);
    assert_eq!(surface.look.color.at(0.0), [3.0, 1.0, 6.0, 1.0]);
    assert_eq!(surface.look.alpha.at(0.125), 0.5);
    assert_eq!(surface.look.blend, EffectBlend::Additive);

    let LayerKind::Surface(bolt) = &effect.layers[1].kind else {
        panic!()
    };
    assert_eq!(bolt.to, Some((1, [0.0; 3])));
    let LayerKind::Surface(pillar) = &effect.layers[3].kind else {
        panic!()
    };
    assert!(matches!(&pillar.shape, Shape::Tube { top } if top.at(0.0) == 0.5));
    assert_eq!(pillar.look.blend, EffectBlend::Alpha);
    assert_eq!(pillar.look.color.at(0.0)[3], 0.8);

    let LayerKind::Particles(embers) = &effect.layers[4].kind else {
        panic!()
    };
    assert_eq!(
        (embers.burst, embers.every, embers.rate.is_some()),
        (Some(60), None, false)
    );
    let style = &embers.style;
    assert_eq!(style.sprite, ParticleSprite::Spark);
    assert_eq!(style.blend, ParticleBlend::Additive);
    assert_eq!(style.life, 0.5..1.5);
    assert_eq!(style.area, SpawnArea::Shell(0.3));
    assert_eq!(style.radial, 4.0..9.0);
    assert_eq!(style.size, [0.08, 0.02]);
    // Degrees in the file, radians in the engine.
    assert!((style.swirl - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert_eq!(style.color[0].to_array(), [16.0, 9.0, 3.5, 1.0]);
    // The layer emits, not the engine.
    assert_eq!((style.rate, style.started), (0.0, false));

    let LayerKind::Particles(smoke) = &effect.layers[5].kind else {
        panic!()
    };
    // What the file does not say is as in the preset.
    let preset = engine::ParticleStyle::smoke();
    assert_eq!(smoke.style.sprite, ParticleSprite::Smoke);
    assert_eq!(smoke.style.life, 1.5..1.5);
    assert_eq!(smoke.style.size, [2.0, 2.0]);
    assert_eq!(smoke.style.wind, preset.wind);
    assert_eq!(smoke.style.color, preset.color);
    assert_eq!(smoke.rate.as_ref().unwrap().at(0.5), 15.0);

    let LayerKind::Particles(motes) = &effect.layers[6].kind else {
        panic!()
    };
    assert_eq!(motes.style.area, SpawnArea::Point);
    assert_eq!(motes.style.size_middle, Some(0.4));
    let tinted = motes.style.color[0];
    assert!((tinted.g - 7.2).abs() < 1e-5 && (tinted.b - 2.7).abs() < 1e-5 && tinted.r == 9.0);
    assert_eq!(motes.style.direction, Vec3::Y);

    let LayerKind::Light(light) = &effect.layers[7].kind else {
        panic!()
    };
    assert_eq!(
        (light.size, light.flicker, light.flicker_speed),
        (1.5, 0.2, 9.0)
    );
    assert_eq!(light.radius.at(0.5), 30.0);
    let LayerKind::Shake(shake) = &effect.layers[8].kind else {
        panic!()
    };
    assert_eq!((shake.frequency, shake.reach), (22.0, 40.0));
    assert_eq!(shake.turn.at(0.0), 1.5);

    // A layer without a length lasts to the end of the effect.
    let off = &effect.layers[9];
    assert_eq!((off.start, off.length, off.enabled), (0.0, 4.0, false));

    let dark = &effect.layers[10];
    assert_eq!((dark.start, dark.length), (0.2, 3.2));
    let LayerKind::Dim(dim) = &dark.kind else {
        panic!()
    };
    assert_eq!((dim.place.at, dim.reach), (1, 80.0));
    assert_eq!(
        (dim.amount.at(0.0), dim.amount.at(0.3), dim.amount.at(1.0)),
        (0.0, 0.6, 0.0)
    );
}

#[test]
fn the_other_test_files_are_sound() {
    for name in ["effects/trail.vfx", "effects/aura.vfx"] {
        let (effect, problems) = Effect::parse(&file(name), None);
        assert_eq!(problems, Problems::default(), "{name}");
        assert!(effect.is_some());
    }
    let (trail, _) = Effect::parse(&file("effects/trail.vfx"), None);
    let trail = trail.unwrap();
    let LayerKind::Ribbon(edge) = &trail.layers[1].kind else {
        panic!()
    };
    assert_eq!((edge.from.0, edge.to.0), (1, 2));
    assert_eq!((edge.part, edge.trail), ([0.9, 1.0], 0.2));
}

#[test]
fn what_is_not_json_says_where() {
    let (effect, problems) = parse(&file("broken/cut_off.vfx"));
    assert!(effect.is_none());
    let error = &problems.errors[0];
    assert!(error.starts_with("is not sound JSON: "), "{error}");
    assert!(error.contains("line 5"), "{error}");
    let (_, problems) = parse("[1, 2]");
    assert_eq!(
        problems.errors,
        ["expected an object { ... } with the effect, found the list [1,2]"]
    );
}

#[test]
fn what_an_effect_needs_is_asked_for() {
    let (effect, problems) = parse("{}");
    assert!(effect.is_none());
    assert_eq!(
        problems.errors,
        [
            "the effect: \"description\": is missing; expected a few words that say what the effect shows",
            "the effect: \"length\": is missing; expected the seconds that the effect lasts",
            "the effect: \"layers\": is missing; expected a list of layers",
        ]
    );
    let (_, problems) = parse(r#"{"description": "x", "length": 0, "layers": [], "loop": 1}"#);
    assert_eq!(
        problems.errors,
        [
            "the effect: \"length\": must be from 0.05 to 600, found 0",
            "the effect: \"loop\": expected true or false, found the number 1",
            "the effect: \"layers\": expected a list of at least one layer, found the list []",
        ]
    );
    let (_, problems) = parse(
        r#"{"description": "x", "length": 1, "version": 2, "points": ["a", "a", 3], "layers": [7]}"#,
    );
    assert_eq!(
        problems.errors,
        [
            "the effect: \"version\": this game reads version 1 only",
            "the effect: \"points\": the point \"a\" is there twice",
            "the effect: \"points\": expected a name in quotes, found the number 3",
            "layer 1: expected an object { ... }, found the number 7",
        ]
    );
}

#[test]
fn an_unknown_field_is_an_error_with_the_word_that_was_meant() {
    let (effect, problems) = parse(&file("broken/typo.vfx"));
    assert!(effect.is_none());
    assert_eq!(problems.errors.len(), 1);
    let error = &problems.errors[0];
    assert!(
        error.starts_with(
            "layer \"glow\": unknown field \"colour\"; did you mean \"color\"? there are: name, "
        ),
        "{error}"
    );
    assert!(error.contains("dissolve_glow"), "{error}");
    // In the effect itself and in the style of particles too.
    let (_, problems) = parse(
        r#"{"description": "x", "length": 1, "lenght": 2, "layers": [{"name": "a", "kind": "light"}]}"#,
    );
    assert!(problems.errors[0]
        .starts_with("the effect: unknown field \"lenght\"; did you mean \"length\"?"));
    let error =
        error_of(r#"{"name": "p", "kind": "particles", "burst": 3, "style": {"gravety": 1}}"#);
    assert!(
        error.starts_with(
            "layer \"p\", style: unknown field \"gravety\"; did you mean \"gravity\"?"
        ),
        "{error}"
    );
}

#[test]
fn a_wrong_type_says_what_was_expected_and_what_was_found() {
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "alpha": "high"}"#),
        "layer \"a\": \"alpha\": expected a number or key frames like \
         [[0, 0.0], [0.2, 1.0, \"out\"], [1, 0.0]], found the text \"high\""
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "offset": [1, 2]}"#),
        "layer \"a\": \"offset\": expected three numbers like [0, 1.5, 0] or key frames like \
         [[0, [0, 0, 0]], [1, [0, 2, 0], \"out\"]], found the list [1,2]"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "spin": "fast"}"#),
        "layer \"a\": \"spin\": expected a number, found the text \"fast\""
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "blend": "add"}"#),
        "layer \"a\": \"blend\": unknown value \"add\"; there are: additive, alpha"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "upright": "yes"}"#),
        "layer \"a\": \"upright\": expected true or false, found the text \"yes\""
    );
    assert_eq!(
        error_of(
            r#"{"name": "a", "kind": "surface", "shape": "quad", "alpha": [[0, 1], [0.5, 0, "bouncy"]]}"#
        ),
        "layer \"a\": \"alpha\": key frame 2: unknown easing the text \"bouncy\"; there are: \
         linear, smooth, in, out, in_strong, out_strong, overshoot, step"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "particles", "burst": 2.5}"#),
        "layer \"a\": \"burst\": expected a whole number of particles, 1 or more, found the number 2.5"
    );
    let error = error_of(
        r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"color": [1, 2, 3]}}"#,
    );
    assert!(
        error.starts_with("layer \"a\", style: \"color\": expected three colours"),
        "{error}"
    );
    let error =
        error_of(r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"area": "shell"}}"#);
    assert!(error.contains("like {\"shell\": 1.5}"), "{error}");
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"life": [2, 1]}}"#),
        "layer \"a\", style: \"life\": the first number must not be larger than the second"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "particles", "burst": 5, "style": "sparks"}"#),
        "layer \"a\": \"style\": expected an object like {\"preset\": \"sparks\"}, found the text \"sparks\""
    );
}

#[test]
fn unknown_names_are_errors_with_the_names_that_exist() {
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "picture": "rune_circle_z"}"#),
        "layer \"a\": \"picture\": unknown picture \"rune_circle_z\"; did you mean \"rune_circle_a\"? \
         there are: beam, noise_cloud, rune_circle_a, slash"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "picture": "beam.png"}"#),
        "layer \"a\": \"picture\": \"beam.png\": give the name of the file without folder and without \".png\""
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "light", "at": "targit"}"#),
        "layer \"a\": \"at\": unknown point \"targit\"; did you mean \"target\"? there are: origin, target \
         (a point must be listed in \"points\" of the effect)"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "smell"}"#),
        "layer \"a\": \"kind\": unknown kind \"smell\"; there are: particles, surface, ribbon, light, shake, dim, flash, plume, sound"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "cube"}"#),
        "layer \"a\": \"shape\": unknown shape \"cube\"; did you mean \"tube\"? there are: quad, billboard, beam, ring, sphere, dome, tube, decal"
    );
    let error = error_of(
        r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"preset": "sparkles"}}"#,
    );
    assert!(
        error.contains("unknown preset \"sparkles\"; did you mean \"sparks\"?"),
        "{error}"
    );
    let error =
        error_of(r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"sprite": "blob"}}"#);
    assert!(
        error.contains("there are: dot, smoke, flame, spark, star, ring, shard, flare"),
        "{error}"
    );
    // Without a list of pictures, any name will do.
    let layer = r#"{"name": "a", "kind": "surface", "shape": "quad", "picture": "anything"}"#;
    let text = format!(r#"{{"description": "x", "length": 1, "layers": [{layer}]}}"#);
    assert!(Effect::parse(&text, None).0.is_some());
}

#[test]
fn a_layer_must_fit_into_the_effect_and_have_what_it_needs() {
    assert_eq!(
        error_of(r#"{"name": "late", "kind": "light", "start": 1.5, "length": 1.0}"#),
        "layer \"late\": \"length\": the layer ends at 2.5 s, after the end of the effect at 2 s; \
         shorten it or make the effect longer"
    );
    assert_eq!(
        error_of(r#"{"name": "late", "kind": "light", "start": 2}"#),
        "layer \"late\": \"start\": the layer starts at 2 s, but the effect ends at 2 s"
    );
    assert_eq!(
        error_of(r#"{"kind": "light"}"#),
        "layer 1: \"name\": is missing; expected a name of its own, to tell the layers apart"
    );
    assert_eq!(
        error_of(r#"{"name": "a"}"#),
        "layer \"a\": \"kind\": is missing; expected one of: particles, surface, ribbon, light, shake, dim, flash, plume, sound"
    );
    let (_, problems) =
        with_layers(r#"{"name": "a", "kind": "light"}, {"name": "a", "kind": "light"}"#);
    assert_eq!(
        problems.errors,
        ["layer \"a\": \"name\": another layer has this name; each needs its own"]
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface"}"#),
        "layer \"a\": \"shape\": is missing; expected one of: quad, billboard, beam, ring, sphere, dome, tube, decal"
    );
    let error = error_of(r#"{"name": "a", "kind": "particles"}"#);
    assert!(
        error.starts_with("layer \"a\": \"burst\": is missing; expected \"burst\""),
        "{error}"
    );
    let error = error_of(r#"{"name": "a", "kind": "ribbon", "from": "origin"}"#);
    assert!(
        error.starts_with("layer \"a\": \"to\": is missing; expected the name of the point"),
        "{error}"
    );
    let error = error_of(r#"{"name": "a", "kind": "shake"}"#);
    assert!(
        error.starts_with("layer \"a\": \"strength\": is missing"),
        "{error}"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "dim"}"#),
        "layer \"a\": \"amount\": is missing; expected how much of the light of the world is \
         taken away, from 0 to 1 (0.5 is dusk, 0.8 is nearly night)"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "flash"}"#),
        "layer \"a\": \"amount\": is missing; expected how much of the picture the flash fills, \
         from 0 to 1 (0.3 is a glare, 1 is nothing but its colour)"
    );
}

#[test]
fn a_field_that_would_do_nothing_is_an_error() {
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "inner": 0.5}"#),
        "layer \"a\": \"inner\": is only for the shape \"ring\""
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "dome", "to": "target"}"#),
        "layer \"a\": \"to\": is only for the shape \"beam\""
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "uv_scroll": [0, 1]}"#),
        "layer \"a\": \"uv_scroll\": does nothing without a \"picture\""
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "mask_scale": [2, 2]}"#),
        "layer \"a\": \"mask_scale\": does nothing without a \"mask\""
    );
    let error =
        error_of(r#"{"name": "a", "kind": "surface", "shape": "beam", "to": "target", "spin": 5}"#);
    assert!(
        error.starts_with("layer \"a\": \"spin\": does nothing on a beam that runs \"to\" a point")
    );
    let error =
        error_of(r#"{"name": "a", "kind": "surface", "shape": "billboard", "tilt": [90, 0, 0]}"#);
    assert!(error.starts_with("layer \"a\": \"tilt\": does nothing on a billboard"));
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "particles", "rate": 5, "every": 1}"#),
        "layer \"a\": \"every\": repeats the \"burst\", and there is none"
    );
    assert_eq!(
        error_of(
            r#"{"name": "a", "kind": "particles", "rate": 5, "style": {"preset": "fire", "tint": [1, 0, 0]}}"#
        ),
        "layer \"a\", style: \"tint\": is only for the preset \"magic\"; give \"color\" instead"
    );
    // The fields of one kind are unknown to another.
    let error = error_of(r#"{"name": "a", "kind": "light", "shape": "quad"}"#);
    assert!(
        error.starts_with("layer \"a\": unknown field \"shape\";"),
        "{error}"
    );
}

#[test]
fn numbers_that_make_no_sense_are_errors() {
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "size": -1}"#),
        "layer \"a\": \"size\": must be from 0 to 1000, found -1"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "light", "start": -1}"#),
        "layer \"a\": \"start\": must be at least 0, found -1"
    );
    assert_eq!(
        error_of(
            r#"{"name": "a", "kind": "ribbon", "from": "origin", "to": "target", "trail": 0}"#
        ),
        "layer \"a\": \"trail\": must be from 0.02 to 5, found 0"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "particles", "burst": 5, "every": 0.001}"#),
        "layer \"a\": \"every\": must be at least 0.02, found 0.001"
    );
    assert_eq!(
        error_of(r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"life": 0}}"#),
        "layer \"a\", style: \"life\": must be from 0.01 to 600, found 0 and 0"
    );
    assert_eq!(
        error_of(
            r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"direction": [0, 0, 0]}}"#
        ),
        "layer \"a\", style: \"direction\": must not be [0, 0, 0]; up is [0, 1, 0]"
    );
    assert_eq!(
        error_of(
            r#"{"name": "a", "kind": "ribbon", "from": "origin", "to": "target", "part": [1, 0.5]}"#
        ),
        "layer \"a\": \"part\": the first number must be smaller than the second, like [0.9, 1]"
    );
}

#[test]
fn numbers_a_little_out_of_range_are_put_right_with_a_warning() {
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "alpha": 1.5}"#),
        "layer \"a\": \"alpha\": 1.5 is not from 0 to 1; 1 is used"
    );
    let layer =
        r#"{"name": "a", "kind": "surface", "shape": "quad", "alpha": [[0, -0.5], [1, 1]]}"#;
    assert_eq!(
        warning_of(layer),
        "layer \"a\": \"alpha\": -0.5 is not from 0 to 1; 0 is used"
    );
    let (effect, _) = with_layers(layer);
    let LayerKind::Surface(surface) = &effect.unwrap().layers[0].kind else {
        panic!()
    };
    assert_eq!(surface.look.alpha.at(0.0), 0.0);

    let warning =
        warning_of(r#"{"name": "a", "kind": "surface", "shape": "quad", "color": [-1, 2, 3, 4]}"#);
    assert!(
        warning.starts_with("layer \"a\": \"color\": red, green and blue must be from 0 to 1000")
    );
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "particles", "burst": 9000}"#),
        "layer \"a\": \"burst\": 9000 is more than 5000; 5000 is used"
    );
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"spread": 200}}"#),
        "layer \"a\", style: \"spread\": 200 is not from 0 to 180; 180 is used"
    );
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "shake", "strength": 5}"#),
        "layer \"a\": \"strength\": 5 is not from 0 to 2; 2 is used"
    );
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "dim", "amount": [[0, 0], [1, 1.5]]}"#),
        "layer \"a\": \"amount\": 1.5 is not from 0 to 1; 1 is used"
    );
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "light", "flicker": 2}"#),
        "layer \"a\": \"flicker\": 2 is not from 0 to 1; 1 is used"
    );
    let warning = warning_of(
        r#"{"name": "a", "kind": "particles", "burst": 5, "style": {"color": [[1, 1, 1, 1], [1, 1, 1, 1], [1, 1, 1, 0.5]]}}"#,
    );
    assert!(warning.contains("vanish all at once"), "{warning}");
    let warning =
        warning_of(r#"{"name": "a", "kind": "particles", "rate": 2000, "style": {"life": 5}}"#);
    assert!(
        warning.contains("about 10000 particles of this layer are alive at once"),
        "{warning}"
    );
    let warning =
        warning_of(r#"{"name": "a", "kind": "surface", "shape": "dome", "dissolve": 0.5}"#);
    assert!(warning.contains("give it a noise as \"mask\""), "{warning}");
}

#[test]
fn every_mistake_of_a_file_is_reported_at_once() {
    let (effect, problems) = parse(&file("broken/several.vfx"));
    assert!(effect.is_none());
    assert_eq!(problems.errors.len(), 5, "{:#?}", problems.errors);
    for (error, layer) in problems.errors.iter().zip(["a", "b", "c", "d", "e"]) {
        assert!(
            error.starts_with(&format!("layer \"{layer}\": ")),
            "{error}"
        );
    }
}

#[test]
fn a_darkening_has_its_defaults_and_its_own_mistakes() {
    let (effect, problems) = with_layers(r#"{"name": "a", "kind": "dim", "amount": 0.5}"#);
    assert_eq!(problems, Problems::default());
    let effect = effect.unwrap();
    let LayerKind::Dim(dim) = &effect.layers[0].kind else {
        panic!()
    };
    assert_eq!(
        (dim.place.at, dim.place.upright, dim.reach),
        (0, false, 60.0)
    );
    assert_eq!(dim.amount.at(0.7), 0.5);

    let error = error_of(r#"{"name": "a", "kind": "dim", "amount": 0.5, "reach": 0}"#);
    assert!(error.starts_with("layer \"a\": \"reach\":"), "{error}");
    let error = error_of(r#"{"name": "a", "kind": "dim", "amount": 0.5, "strength": 1}"#);
    assert_eq!(
        error,
        "layer \"a\": unknown field \"strength\"; there are: name, note, enabled, start, length, \
         kind, at, offset, upright, amount, reach"
    );
    let error = error_of(r#"{"name": "a", "kind": "dim", "amount": 0.5, "at": "targit"}"#);
    assert!(error.contains("unknown point \"targit\""), "{error}");
}

#[test]
fn a_flash_has_its_defaults_and_its_own_mistakes() {
    let (effect, problems) = with_layers(r#"{"name": "a", "kind": "flash", "amount": 0.5}"#);
    assert_eq!(problems, Problems::default());
    let effect = effect.unwrap();
    assert_eq!(effect.layers[0].kind.name(), "flash");
    let LayerKind::Flash(flash) = &effect.layers[0].kind else {
        panic!()
    };
    assert_eq!(
        (flash.place.at, flash.place.upright, flash.reach),
        (0, false, 60.0)
    );
    assert_eq!(flash.amount.at(0.7), 0.5);
    // White, if the file names no colour.
    assert_eq!(flash.color.at(0.3), [1.0; 4]);

    // As the file of the documentation has it: a colour, a curve, a point.
    let (effect, problems) = parse(
        r#"{"description": "x", "length": 4, "points": ["target"], "layers": [
            {"name": "white-out", "kind": "flash", "start": 3.48, "length": 0.5, "at": "target",
             "color": [1.0, 0.95, 0.85], "amount": [[0, 1.0], [0.4, 1.0], [1, 0.0, "in"]],
             "reach": 300}]}"#,
    );
    assert_eq!(problems, Problems::default());
    let effect = effect.unwrap();
    let LayerKind::Flash(flash) = &effect.layers[0].kind else {
        panic!()
    };
    assert_eq!((flash.place.at, flash.reach), (1, 300.0));
    assert_eq!(flash.color.at(0.5), [1.0, 0.95, 0.85, 1.0]);
    assert_eq!(
        (
            flash.amount.at(0.0),
            flash.amount.at(0.4),
            flash.amount.at(1.0)
        ),
        (1.0, 1.0, 0.0)
    );
    // A colour may change on the way.
    let (effect, problems) = with_layers(
        r#"{"name": "a", "kind": "flash", "amount": 1, "color": [[0, [1, 1, 1]], [1, [1, 0.5, 0]]]}"#,
    );
    assert_eq!(problems, Problems::default());
    let LayerKind::Flash(flash) = &effect.unwrap().layers[0].kind else {
        panic!()
    };
    assert_eq!(flash.color.at(1.0), [1.0, 0.5, 0.0, 1.0]);

    // It is a colour of the screen, not a brightness.
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "flash", "amount": 1, "color": [8, 4, 1]}"#),
        "layer \"a\": \"color\": red, green and blue must be from 0 to 1 and the fourth number \
         from 0 to 1; the nearest allowed numbers are used"
    );
    assert_eq!(
        warning_of(r#"{"name": "a", "kind": "flash", "amount": [[0, 0], [1, 1.5]]}"#),
        "layer \"a\": \"amount\": 1.5 is not from 0 to 1; 1 is used"
    );
    let error = error_of(r#"{"name": "a", "kind": "flash", "amount": 0.5, "reach": 0}"#);
    assert!(error.starts_with("layer \"a\": \"reach\":"), "{error}");
    let error = error_of(r#"{"name": "a", "kind": "flash", "amount": 0.5, "intensity": 1}"#);
    assert_eq!(
        error,
        "layer \"a\": unknown field \"intensity\"; there are: name, note, enabled, start, length, \
         kind, at, offset, upright, amount, color, reach"
    );
    let error = error_of(r#"{"name": "a", "kind": "flash", "amount": 0.5, "at": "targit"}"#);
    assert!(error.contains("unknown point \"targit\""), "{error}");
}

#[test]
fn a_cloud_of_smoke_has_its_defaults_and_its_own_mistakes() {
    let (effect, problems) = with_layers(
        r#"{"name": "cloud", "kind": "plume", "form": "mushroom", "at": "target",
            "cap_height": [[0, 4], [1, 30]], "cap_radius": 12, "heat": [[0, 1], [1, 0]],
            "roll_speed": 0.2}"#,
    );
    assert!(problems.errors.is_empty(), "{:?}", problems.errors);
    let effect = effect.unwrap();
    let LayerKind::Plume(plume) = &effect.layers[0].kind else {
        panic!("not a plume");
    };
    assert_eq!(plume.place.at, 1);
    let PlumeShape::Mushroom {
        cap_height, stem, ..
    } = &plume.shape
    else {
        panic!("not a mushroom");
    };
    assert_eq!(cap_height.at(0.5), 17.0);
    assert_eq!(stem.at(0.0), 1.5);
    assert_eq!((plume.lumps.at(0.0), plume.roll_speed), (1.0, 0.2));
    assert_eq!(plume.fizzle.at(1.0), 0.0);
    assert_eq!(plume.heat.at(1.0), 0.0);

    assert_eq!(
        error_of(r#"{"name": "a", "kind": "plume", "form": "pillar"}"#),
        "layer \"a\": \"form\": unknown form \"pillar\"; there are: ball, mushroom"
    );
    assert!(
        error_of(r#"{"name": "a", "kind": "plume", "form": "ball", "stem": 2}"#)
            .contains("is only for the form \"mushroom\"")
    );
    assert!(
        error_of(r#"{"name": "a", "kind": "plume", "form": "mushroom", "cap_height": 9}"#)
            .contains("\"cap_radius\"")
    );
}
