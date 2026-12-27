//! The screen in the world: what the game offers it by name. The client
//! gives the real values; the editor shows the samples.

use crate::catalogue::{flag, part, text, Catalogue, GamePart, Sample, Value};
use crate::screen::Screen;

/// Where the screen is kept, from the folder of the game.
pub const FILE: &str = "assets/ui/hud.json";

const BUILT_IN: &str = include_str!("../../../assets/ui/hud.json");

/// The screen as it comes with the program, for when there is no file.
pub fn built_in() -> Screen {
    Screen::parse(BUILT_IN).expect("the screen that comes with the program is sound")
}

pub const VALUES: &[Value] = &[
    text("player.name", "Aldric", "The name of the character"),
    text("player.level", "12", "The level of the character"),
    text("player.gold", "1,284", "The gold the character owns"),
    text("player.health", "186", "Health now"),
    text("player.health.max", "240", "Health when unhurt"),
    part("player.health.part", "0.78", "How much health is left"),
    text("player.mana", "74", "Mana now"),
    text("player.mana.max", "120", "Mana when full"),
    part("player.mana.part", "0.62", "How much mana is left"),
    text("player.attack", "31", "Attack of the character"),
    text("player.defense", "18", "Defense of the character"),
    part("player.experience.part", "0.4", "The way to the next level"),
    flag("player.dead", "false", "The character is dead"),
    flag("player.in_party", "true", "The character is in a party"),
    text("place.name", "Greenfields", "The name of the place"),
    text(
        "connection",
        "24 ms   144 fps  6.9 ms",
        "Delay to the server, and pictures per second if they are shown",
    ),
    flag("help.open", "false", "The help is open"),
];

/// What a button can do.
/// Its buttons are in the slots of the script `hud`.
pub const ACTIONS: &[(&str, &str)] = &[];

pub const GAME_PARTS: &[GamePart] = &[
    GamePart {
        name: "party",
        size: [396.0, 120.0],
        about: "The members of the party; grows downwards",
    },
    GamePart {
        name: "target",
        size: [380.0, 86.0],
        about: "The chosen monster, player or trader with its buttons",
    },
    GamePart {
        name: "banner",
        size: [900.0, 136.0],
        about: "Big announcements such as a new level, and news of quests in smaller lines",
    },
    GamePart {
        name: "minimap",
        size: [250.0, 250.0],
        about: "The map around the character, as a circle; only while no window is open at the right",
    },
    GamePart {
        name: "tracker",
        size: [320.0, 240.0],
        about: "What the active quests ask for now; grows downwards, only while no window is open at the right",
    },
    GamePart {
        name: "action_bar",
        size: [714.0, 110.0],
        about: "Attack, skills, potions, windows and the experience bar",
    },
];

/// Everything the game offers this screen.
pub const CATALOGUE: Catalogue = Catalogue {
    values: VALUES,
    actions: ACTIONS,
    game_parts: GAME_PARTS,
};

/// The samples of [`VALUES`], for the editor and for tests.
pub fn sample() -> Sample {
    Sample(&CATALOGUE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_screen_is_sound() {
        let screen = built_in();
        assert_eq!(screen.problems(), Vec::<String>::new());
        // With its components: the actions of buttons are set on their instances.
        let shown = crate::Components::located().expand(&screen);
        assert_eq!(shown.problems(), Vec::<String>::new());
        assert_eq!(CATALOGUE.unknown(&shown), Vec::<String>::new());
        let scripts = crate::script::problems(&shown, true);
        assert_eq!(scripts, Vec::<String>::new());
        // As the editor would save it.
        assert_eq!(
            screen.to_text().replace("\r\n", "\n"),
            BUILT_IN.replace("\r\n", "\n")
        );
    }
}
