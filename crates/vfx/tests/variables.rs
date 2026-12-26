//! Variables of an effect and the variants that set them.

use std::path::PathBuf;

use vfx::{read_variants, write_variants, Effect, LayerKind, Library, Setting, Settings, Variants};

const FIRE: &str = r#"{
  "description": "a light",
  "length": 2,
  "variables": {
    "glow": {"value": [1, 0.5, 0.25], "note": "its colour"},
    "power": {"value": 2, "least": 1, "most": 4}
  },
  "layers": [
    {"name": "light", "kind": "light", "color": ["$glow.r", "$glow.g * 2", 0],
     "intensity": [[0, 0], [1, "$power * 5"]], "radius": "$power"},
    {"name": "disc", "kind": "surface", "shape": "quad", "color": "$glow * 3"}
  ]
}"#;

fn light(effect: &Effect) -> ([f32; 3], f32, f32) {
    let LayerKind::Light(light) = &effect.layers[0].kind else {
        panic!("not a light");
    };
    let color = light.color.at(0.0);
    (
        [color[0], color[1], color[2]],
        light.intensity.at(1.0),
        light.radius.at(0.0),
    )
}

fn errors(text: &str) -> String {
    let (effect, problems) = Effect::parse(text, None);
    assert!(effect.is_none());
    problems.errors.join("\n")
}

#[test]
fn a_name_stands_for_what_its_variable_is_set_to() {
    let (effect, problems) = Effect::parse(FIRE, None);
    assert_eq!(problems.warnings, Vec::<String>::new());
    let effect = effect.unwrap_or_else(|| panic!("{:?}", problems.errors));
    assert_eq!(light(&effect), ([1.0, 1.0, 0.0], 10.0, 2.0));
    let names: Vec<&str> = effect.variables.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["glow", "power"]);
    assert_eq!(effect.variables[0].note, "its colour");
    assert_eq!(
        (effect.variables[0].least, effect.variables[0].most),
        (0.0, 1.0)
    );

    let mut settings = Settings::new();
    settings.insert("glow".into(), Setting::Color([0.5, 0.25, 1.0]));
    // Out of its bounds: the nearest that is allowed.
    settings.insert("power".into(), Setting::Number(9.0));
    let (effect, _) = Effect::parse_with(FIRE, None, &settings);
    assert_eq!(light(&effect.unwrap()), ([0.5, 0.5, 0.0], 20.0, 4.0));

    // What does not fit is left as it was, and said.
    let mut settings = Settings::new();
    settings.insert("power".into(), Setting::Color([1.0; 3]));
    settings.insert("pwer".into(), Setting::Number(1.0));
    let (effect, problems) = Effect::parse_with(FIRE, None, &settings);
    assert_eq!(light(&effect.unwrap()).2, 2.0);
    assert!(problems.warnings[0].contains("\"power\" is a number, but was set to a colour"));
    assert!(problems.warnings[1].contains("unknown variable \"pwer\"; did you mean \"power\"?"));
}

#[test]
fn what_is_wrong_with_variables_is_said() {
    let with = |variables: &str, color: &str| {
        format!(
            r#"{{"description": "x", "length": 1, "variables": {variables},
            "layers": [{{"name": "a", "kind": "light", "color": {color}}}]}}"#
        )
    };
    let glow = r#"{"glow": {"value": [1, 1, 1]}}"#;
    assert!(errors(&with(glow, r#""$glo""#))
        .contains("unknown variable \"glo\"; did you mean \"glow\"?"));
    assert!(errors(&with(glow, r#""$glow * x""#)).contains("after * a number is expected"));
    assert!(errors(&with(glow, r#"["$glow.x", 0, 0]"#)).contains("the parts r, g and b"));
    assert!(errors(&with(r#"{"n": {"value": 1}}"#, "[1, 1, 1]"))
        .contains("needs \"least\" and \"most\""));
    assert!(errors(&with(
        r#"{"n": {"value": 5, "least": 0, "most": 2}}"#,
        "[1, 1, 1]"
    ))
    .contains("is not between 0 and 2"));
    assert!(
        errors(&with(r#"{"My Size": {"value": [1, 1, 1]}}"#, "[1, 1, 1]"))
            .contains("small letters, digits and _")
    );
    assert!(errors(&with(
        r#"{"n": {"value": 1, "least": 0, "most": 2}}"#,
        r#"["$n.r", 0, 0]"#
    ))
    .contains("is a number and has no parts"));
    // One that nothing uses is only a warning.
    let (effect, problems) = Effect::parse(&with(glow, "[1, 1, 1]"), None);
    assert!(effect.is_some());
    assert!(problems.warnings[0].contains("\"glow\" is used nowhere"));
}

#[test]
fn variants_are_written_and_read() {
    let mut variants = Variants::new();
    let mut blue = Settings::new();
    blue.insert("glow".into(), Setting::Color([0.0, 0.5, 1.0]));
    blue.insert("power".into(), Setting::Number(3.0));
    variants.insert("blue".into(), blue);
    variants.insert("plain".into(), Settings::new());
    assert_eq!(read_variants(&write_variants(&variants)), Ok(variants));
    assert!(read_variants("[]")
        .unwrap_err()
        .contains("expected an object of variants"));
    assert!(read_variants(r#"{"Blue One": {}}"#)
        .unwrap_err()
        .contains("small letters"));
    assert!(read_variants(r#"{"blue": {"glow": "red"}}"#)
        .unwrap_err()
        .contains("variant \"blue\": \"glow\" must be a number or a colour"));
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mmo-vfx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn a_library_plays_variants_by_name_and_saves_them() {
    let folder = scratch("variants");
    std::fs::write(folder.join("fire.vfx"), FIRE).unwrap();
    std::fs::write(
        folder.join("fire.variants"),
        r#"{"strong": {"power": 4}, "odd": {"pwer": 1}}"#,
    )
    .unwrap();
    let mut library = Library::open(&folder);
    assert_eq!(library.errors(), Vec::<String>::new());
    assert_eq!(library.names().collect::<Vec<_>>(), ["fire"]);
    assert_eq!(light(library.get("fire").unwrap()).2, 2.0);
    assert_eq!(light(library.get("fire:strong").unwrap()).2, 4.0);
    assert!(library.get("fire:weak").is_none());
    // A setting for a variable that is not there is said, with its variant.
    let warnings = library.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].starts_with("fire.variants: variant \"odd\": "));

    // Something that is tried out is played instead, until it is taken back.
    let mut settings = Settings::new();
    settings.insert("power".into(), Setting::Number(3.0));
    let tried = library.with_settings("fire", &settings).unwrap();
    library.try_out("fire", Some(tried));
    assert_eq!(light(library.get("fire").unwrap()).2, 3.0);
    library.try_out("fire", None);
    assert_eq!(light(library.get("fire").unwrap()).2, 2.0);

    let mut variants = library.variants("fire").unwrap().clone();
    variants.remove("odd");
    variants.insert("mild".into(), settings);
    library.save_variants("fire", &variants).unwrap();
    assert_eq!(light(library.get("fire:mild").unwrap()).2, 3.0);
    assert!(library.get("fire:odd").is_none() && library.warnings().is_empty());
    // Without any, there is no file.
    library.save_variants("fire", &Variants::new()).unwrap();
    assert!(!folder.join("fire.variants").exists() && library.get("fire:mild").is_none());
    let _ = std::fs::remove_dir_all(&folder);
}

/// The effects of the game: each is sound as it is written, as each of its
/// variants, and with every variable at the least and at the most it may be
/// set to.
#[test]
fn the_effects_of_the_game_are_sound_at_the_bounds_of_their_variables() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/vfx");
    let library = Library::open(&folder);
    assert_eq!(library.errors(), Vec::<String>::new());
    assert_eq!(library.warnings(), Vec::<String>::new());
    let names: Vec<String> = library.names().map(str::to_owned).collect();
    assert!(names.len() >= 6, "{names:?}");
    for name in &names {
        let effect = library.get(name).unwrap();
        for variant in library.variants(name).unwrap().keys() {
            assert!(library.get(&format!("{name}:{variant}")).is_some());
        }
        for variable in &effect.variables {
            for bound in [variable.least, variable.most] {
                let setting = match variable.default {
                    Setting::Number(_) => Setting::Number(bound),
                    Setting::Color(_) => Setting::Color([bound; 3]),
                };
                let mut settings = Settings::new();
                settings.insert(variable.name.clone(), setting);
                assert!(
                    library.with_settings(name, &settings).is_some(),
                    "{name}: \"{}\" set to {bound} gives no effect",
                    variable.name
                );
            }
        }
    }
}
