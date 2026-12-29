//! A folder of `.vfx` files: what is read, what is reported, and reading
//! again what changes.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ids::AssetId;
use vfx::{Effect, Library, Player, Points, Recording};

fn here(folder: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(folder)
}

/// The pictures of the game.
fn pictures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/vfx/pictures")
}

/// An empty folder of its own for one test, with a folder for pictures in it.
fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mmo-vfx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("pictures")).unwrap();
    folder
}

const ONE: AssetId = AssetId::known("11111111-0000-4000-8000-000000000001");
const TWO: AssetId = AssetId::known("22222222-0000-4000-8000-000000000002");
const THREE: AssetId = AssetId::known("33333333-0000-4000-8000-000000000003");

fn effect(id: AssetId, name: &str, shape: &str) -> String {
    format!(
        r#"{{"id": "{id}", "name": "{name}", "description": "a test", "length": 1, "layers": [
            {{"name": "a", "kind": "surface", "shape": "{shape}", "picture": "glow"}}]}}"#
    )
}

/// What is played for somebody who types this.
fn get<'a>(library: &'a Library, name: &str) -> Option<&'a Arc<Effect>> {
    library.get(&library.find(name).ok()?)
}

/// So that a file written again has another time even on a coarse clock.
fn wait() {
    std::thread::sleep(Duration::from_millis(30));
}

#[test]
fn the_test_effects_are_sound_with_the_pictures_of_the_game() {
    let library = Library::open_with_pictures(here("effects"), pictures());
    assert_eq!(library.errors(), Vec::<String>::new());
    assert_eq!(library.warnings(), Vec::<String>::new());
    assert_eq!(
        library.names().collect::<Vec<_>>(),
        ["all_kinds", "aura", "trail"]
    );
    assert!(library.picture_names().any(|name| name == "rune_circle_a"));
    assert_eq!(get(&library, "aura").unwrap().length, 2.0);
    let error = library.find("nothing").unwrap_err();
    assert_eq!(
        error,
        "there is no effect \"nothing\"; there are all_kinds, aura, trail"
    );
    let report = library.reports().next().unwrap();
    assert_eq!(report.name, "all_kinds");
    assert!(report.file.ends_with("all_kinds.vfx"));
}

#[test]
fn one_bad_file_does_not_stop_the_others_and_every_error_names_its_file() {
    let folder = scratch("mixed");
    for file in [
        "effects/aura.vfx",
        "broken/typo.vfx",
        "broken/several.vfx",
        "broken/cut_off.vfx",
    ] {
        let name = Path::new(file).file_name().unwrap();
        std::fs::copy(here("").join(file), folder.join(name)).unwrap();
    }
    std::fs::write(folder.join("notes.txt"), "not an effect").unwrap();
    let library = Library::open_with_pictures(&folder, pictures());
    assert_eq!(library.names().collect::<Vec<_>>(), ["aura"]);
    assert_eq!(library.reports().count(), 4);
    let errors = library.errors();
    assert_eq!(errors.len(), 7, "{errors:#?}");
    assert!(
        errors[0].starts_with("cut_off.vfx: is not sound JSON: "),
        "{}",
        errors[0]
    );
    assert!(errors[1].starts_with("several.vfx: layer \"a\": \"alpha\": expected a number"));
    assert!(errors[2]
        .starts_with("several.vfx: layer \"b\": \"picture\": unknown picture \"rune_circle_z\""));
    // The pictures that there are, are named.
    assert!(
        errors[2].contains("rune_circle_a, rune_circle_b"),
        "{}",
        errors[2]
    );
    assert!(errors[6].starts_with("typo.vfx: layer \"glow\": unknown field \"colour\""));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_folder_that_is_not_there_is_an_error_and_no_panic() {
    let library = Library::open(here("no such folder"));
    let errors = library.errors();
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].starts_with("cannot read the folder "),
        "{}",
        errors[0]
    );
    assert_eq!(library.names().count(), 0);
}

/// Asks as frames do, until something has changed or it takes far too long.
fn noticed(library: &mut Library) -> bool {
    (0..500).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        library.refresh()
    })
}

#[test]
fn changed_new_and_removed_files_are_read_again() {
    let folder = scratch("reload");
    std::fs::write(folder.join("pictures/glow.png"), "").unwrap();
    std::fs::write(folder.join("one.vfx"), effect(ONE, "one", "quad")).unwrap();
    let mut library = Library::open(&folder);
    assert_eq!(library.errors(), Vec::<String>::new());
    assert_eq!(library.names().collect::<Vec<_>>(), ["one"]);
    assert!(!library.refresh_now(), "nothing has changed");
    let before = get(&library, "one").unwrap().clone();

    // An effect that plays while its file is saved again shows the new one.
    let mut player = Player::new();
    let id = player.play(&library, ONE, Points::default(), 0.0).unwrap();
    player.set_held(id, true);
    let mut stage = Recording::new();
    player.update(&mut stage, &library, 0.1, engine::Vec3::ZERO);
    assert_eq!(stage.surfaces()[0].0, engine::EffectShape::Quad);

    wait();
    std::fs::write(folder.join("one.vfx"), effect(ONE, "one", "dome")).unwrap();
    std::fs::write(folder.join("two.vfx"), effect(TWO, "two", "ring")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.names().collect::<Vec<_>>(), ["one", "two"]);
    assert_ne!(get(&library, "one").unwrap(), &before);
    stage.clear();
    player.update(&mut stage, &library, 0.2, engine::Vec3::ZERO);
    assert_eq!(stage.surfaces()[0].0, engine::EffectShape::Dome);

    // A file that goes wrong keeps what it was, and says why.
    wait();
    std::fs::write(folder.join("one.vfx"), effect(ONE, "one", "cube")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.errors().len(), 1);
    assert!(
        library.errors()[0].starts_with("one.vfx: layer \"a\": \"shape\": unknown shape \"cube\"")
    );
    assert!(get(&library, "one").is_some());
    stage.clear();
    player.update(&mut stage, &library, 0.3, engine::Vec3::ZERO);
    assert_eq!(stage.surfaces()[0].0, engine::EffectShape::Dome);
    // Put right, the error is gone.
    wait();
    std::fs::write(folder.join("one.vfx"), effect(ONE, "one", "sphere")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.errors(), Vec::<String>::new());

    // A picture that goes away makes the files wrong that name it; back
    // again, they are right.
    std::fs::remove_file(folder.join("pictures/glow.png")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.errors().len(), 2);
    assert!(library.errors()[0].contains("unknown picture \"glow\"; there are: none"));
    std::fs::write(folder.join("pictures/glow.png"), "").unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.errors(), Vec::<String>::new());

    // A removed file is gone, and what played of it ends.
    std::fs::remove_file(folder.join("one.vfx")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.names().collect::<Vec<_>>(), ["two"]);
    player.update(&mut stage, &library, 0.4, engine::Vec3::ZERO);
    assert!(!player.is_playing(id));

    // Asked in every frame, a thread looks at the folder now and then.
    std::fs::write(folder.join("three.vfx"), effect(THREE, "three", "quad")).unwrap();
    assert!(!library.refresh(), "too soon after the last look");
    assert!(noticed(&mut library));
    assert_eq!(library.names().count(), 2);
    std::fs::remove_file(folder.join("three.vfx")).unwrap();
    assert!(noticed(&mut library));
    assert_eq!(library.names().count(), 1);
    // What was read at once is no news from the thread.
    wait();
    std::fs::write(folder.join("two.vfx"), effect(TWO, "two", "quad")).unwrap();
    assert!(library.refresh_now());
    std::thread::sleep(Duration::from_millis(900));
    assert!(!library.refresh());
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The example in `VFX.md` is a sound effect with the pictures of the game.
#[test]
fn the_examples_of_the_reference_are_sound() {
    let reference = std::fs::read_to_string(here("../VFX.md")).unwrap();
    let pictures = Library::open_with_pictures(here("no such folder"), pictures());
    let names = pictures.picture_names().map(str::to_owned).collect();
    let mut examples = 0;
    for block in reference.split("```json").skip(1) {
        let text = block.split("```").next().unwrap();
        // Whole effects only; pieces of one are shown in the same way.
        if !text.trim_start().starts_with('{') || !text.contains("\"layers\"") {
            continue;
        }
        let (effect, problems) = vfx::Effect::parse(text, Some(&names));
        assert!(effect.is_some(), "{:#?}\nin\n{text}", problems.errors);
        assert_eq!(problems.warnings, Vec::<String>::new());
        examples += 1;
    }
    assert!(examples >= 1);
}

#[test]
fn a_file_can_be_renamed_and_moved_and_a_copy_is_told() {
    let folder = scratch("moved");
    std::fs::write(folder.join("pictures/glow.png"), "").unwrap();
    std::fs::write(folder.join("one.vfx"), effect(ONE, "one", "quad")).unwrap();
    let mut library = Library::open(&folder);
    let mut player = Player::new();
    let id = player.play(&library, ONE, Points::default(), 0.0).unwrap();

    std::fs::create_dir_all(folder.join("fire/small")).unwrap();
    let moved = folder.join("fire/small/another.vfx");
    std::fs::rename(folder.join("one.vfx"), &moved).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.errors(), Vec::<String>::new());
    assert_eq!(library.report(ONE).unwrap().file, moved);
    assert_eq!(library.find("one"), Ok(ONE.into()));
    assert_eq!(library.find(&ONE.to_string()), Ok(ONE.into()));
    let mut stage = Recording::new();
    player.update(&mut stage, &library, 0.1, engine::Vec3::ZERO);
    assert!(player.is_playing(id), "it is still the same effect");

    // Another name in the file, and only people notice.
    wait();
    std::fs::write(&moved, effect(ONE, "blast", "quad")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.names().collect::<Vec<_>>(), ["blast"]);
    player.update(&mut stage, &library, 0.2, engine::Vec3::ZERO);
    assert!(player.is_playing(id));

    // Two may have the same name, but then the name is not enough.
    std::fs::write(folder.join("two.vfx"), effect(TWO, "blast", "ring")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.errors(), Vec::<String>::new());
    let error = library.find("blast").unwrap_err();
    for part in [
        "several",
        "two.vfx (22222222-",
        "fire/small/another.vfx (1111",
    ] {
        assert!(error.contains(part), "{error}");
    }

    // A copy has the same id: the error names both files, and stays until it is gone.
    std::fs::copy(folder.join("two.vfx"), folder.join("two copy.vfx")).unwrap();
    assert!(library.refresh_now());
    assert!(!library.refresh_now());
    let errors = library.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("two copy.vfx and two.vfx"), "{errors:?}");
    std::fs::remove_file(folder.join("two copy.vfx")).unwrap();
    assert!(library.refresh_now());
    assert_eq!(library.errors(), Vec::<String>::new());

    // Without an id nothing can name it; a new one is offered.
    let text = effect(THREE, "three", "quad").replace(&format!("\"id\": \"{THREE}\", "), "");
    std::fs::write(folder.join("three.vfx"), text).unwrap();
    assert!(library.refresh_now());
    let errors = library.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("three.vfx: \"id\": is missing; this one is new"));
    std::fs::remove_dir_all(&folder).unwrap();
}
