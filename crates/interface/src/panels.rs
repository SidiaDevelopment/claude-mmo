//! Panels: windows of the game that are screens in files of their own. A
//! panel is read from its file when it opens and forgotten when it closes,
//! so that only what is on the screen is kept and looked after.
//!
//! A new panel needs a file in [`FOLDER`], an entry in [`PANELS`] with what
//! the game offers it, a script for its buttons (see [`crate::script`]), and a place in the client that opens it and gives it
//! its values.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::catalogue::{flag, text, Catalogue, GamePart};
use crate::file::{locate, ScreenFile};
use crate::screen::Screen;

/// Where the files of the panels are, from the folder of the game.
pub const FOLDER: &str = "assets/ui/panels";

/// A panel the game knows.
#[derive(Clone, Copy, Debug)]
pub struct Panel {
    /// Also the name of its screen and of its file, without `.json`.
    pub name: &'static str,
    pub about: &'static str,
    pub catalogue: Catalogue,
    /// The file as it comes with the program.
    built_in: &'static str,
}

impl Panel {
    /// The panel as it comes with the program, for when there is no file.
    pub fn built_in(&self) -> Screen {
        Screen::parse(self.built_in).expect("the panels that come with the program are sound")
    }
}

pub const PANELS: &[Panel] = &[
    Panel {
        name: "death",
        about: "Shown while the character is dead",
        catalogue: Catalogue {
            values: &[],
            actions: &[],
            game_parts: &[],
        },
        built_in: include_str!("../../../assets/ui/panels/death.json"),
    },
    Panel {
        name: "help",
        about: "The keys and what there is to do",
        catalogue: Catalogue {
            values: &[text(
                "logout.seconds",
                "5",
                "Seconds that leaving the world takes",
            )],
            actions: &[],
            game_parts: &[],
        },
        built_in: include_str!("../../../assets/ui/panels/help.json"),
    },
    Panel {
        name: "inventory",
        about: "The bag and what is worn",
        catalogue: Catalogue {
            values: &[
                text("player.attack", "31", "Attack of the character"),
                text("player.defense", "18", "Defense of the character"),
                text("player.gold", "1,284", "Gold of the character, with commas"),
                text("bag.used", "7", "Places of the bag that are taken"),
                text("bag.size", "30", "Places of the bag"),
            ],
            actions: &[],
            game_parts: &[
                part(
                    "worn",
                    [293.0, 84.0],
                    "The places for what is worn, with their names",
                ),
                part("bag", [402.0, 334.0], "The places of the bag, six in a row"),
                part(
                    "details",
                    [402.0, 104.0],
                    "The chosen item and what can be done with it",
                ),
            ],
        },
        built_in: include_str!("../../../assets/ui/panels/inventory.json"),
    },
    Panel {
        name: "destroy",
        about: "Asks before an item is destroyed",
        catalogue: Catalogue {
            values: &[text("item.name", "3 Wolf Pelts", "The item, with how many")],
            actions: &[],
            game_parts: &[],
        },
        built_in: include_str!("../../../assets/ui/panels/destroy.json"),
    },
    Panel {
        name: "social",
        about: "Friends, party and guild",
        catalogue: Catalogue {
            values: &[
                flag("tab.friends", "true", "The friends are shown"),
                flag("tab.party", "false", "The party is shown"),
                flag("tab.guild", "false", "The guild is shown"),
            ],
            actions: &[],
            game_parts: &[part(
                "lists",
                [402.0, 494.0],
                "The name field and the list of the chosen tab",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/social.json"),
    },
    Panel {
        name: "shop",
        about: "The merchant: buy and sell",
        catalogue: Catalogue {
            values: &[
                text("shop.name", "Tobias the Merchant", "Name of the merchant"),
                text("player.gold", "1,284", "Gold of the character, with commas"),
                flag("tab.buy", "true", "The goods of the merchant are shown"),
                flag("tab.sell", "false", "The bag is shown, to sell from"),
            ],
            actions: &[],
            game_parts: &[part(
                "goods",
                [540.0, 510.0],
                "The list of things to buy or to sell",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/shop.json"),
    },
    Panel {
        name: "dialogue",
        about: "A conversation: what is said and what can be answered",
        catalogue: Catalogue {
            values: &[
                text(
                    "talk.name",
                    "Osric Crumb",
                    "Who says the line; nothing for the narrator",
                ),
                flag(
                    "talk.listening",
                    "false",
                    "There is a line and nothing to choose",
                ),
                flag("talk.choosing", "true", "There are answers to choose from"),
                flag(
                    "talk.ready",
                    "true",
                    "The server waits for the player and not the other way round",
                ),
            ],
            actions: &[],
            game_parts: &[
                part(
                    "line",
                    [844.0, 84.0],
                    "What was said last; scrolls if it is long",
                ),
                part(
                    "answers",
                    [844.0, 160.0],
                    "The answers, each a button with its key; scrolls",
                ),
            ],
        },
        built_in: include_str!("../../../assets/ui/panels/dialogue.json"),
    },
    Panel {
        name: "map",
        about: "The whole map where the character is",
        catalogue: Catalogue {
            values: &[text("map.name", "Stonebridge", "Name of the map")],
            actions: &[],
            game_parts: &[part(
                "map",
                [772.0, 794.0],
                "The map from above, with who and what is known to be there",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/map.json"),
    },
    Panel {
        name: "quests",
        about: "The quests of the character",
        catalogue: Catalogue {
            values: &[],
            actions: &[],
            game_parts: &[part(
                "list",
                [402.0, 794.0],
                "The active quests with what to do, and the finished ones folded",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/quests.json"),
    },
    Panel {
        name: "trade",
        about: "A trade between two players",
        catalogue: Catalogue {
            values: &[
                text("trade.partner", "Bob", "Name of the other player"),
                text(
                    "trade.confirm",
                    "Confirm this trade",
                    "What the confirm button says now",
                ),
                flag("trade.ready", "true", "The offers can be confirmed now"),
            ],
            actions: &[],
            game_parts: &[
                part(
                    "mine",
                    [264.0, 324.0],
                    "What the player gives, and whether it is confirmed",
                ),
                part(
                    "theirs",
                    [264.0, 324.0],
                    "What the player gets, and whether it is confirmed",
                ),
                part("gold", [264.0, 34.0], "The field that offers gold"),
                part("notice", [540.0, 80.0], "What happened last in the trade"),
            ],
        },
        built_in: include_str!("../../../assets/ui/panels/trade.json"),
    },
    Panel {
        name: "trade_ended",
        about: "What became of a trade",
        catalogue: Catalogue {
            values: &[
                flag("trade.done", "true", "The trade was completed"),
                flag("trade.failed", "false", "The trade did not happen"),
                text(
                    "trade.reason",
                    "You and Bob have traded.",
                    "How the trade ended",
                ),
            ],
            actions: &[],
            game_parts: &[part(
                "summary",
                [540.0, 140.0],
                "What was given and received",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/trade_ended.json"),
    },
    Panel {
        name: "invitation",
        about: "An invitation to trade, to a party or to a guild; one for each",
        catalogue: Catalogue {
            values: &[
                text(
                    "invite.text",
                    "Bob wants to trade with you",
                    "Who invites to what",
                ),
                text(
                    "invite.seconds",
                    "24",
                    "Seconds until the invitation is gone",
                ),
                flag("invite.open", "true", "It can be accepted now"),
            ],
            actions: &[],
            game_parts: &[],
        },
        built_in: include_str!("../../../assets/ui/panels/invitation.json"),
    },
    Panel {
        name: "asking",
        about: "Shown while another player is asked to trade",
        catalogue: Catalogue {
            values: &[
                text("asked.name", "Bob", "Who was asked"),
                text("asked.seconds", "24", "Seconds until the question is gone"),
            ],
            actions: &[],
            game_parts: &[],
        },
        built_in: include_str!("../../../assets/ui/panels/asking.json"),
    },
    Panel {
        name: "menu",
        about: "The menu, over the world",
        catalogue: Catalogue {
            values: &[],
            actions: &[],
            game_parts: &[],
        },
        built_in: include_str!("../../../assets/ui/panels/menu.json"),
    },
    Panel {
        name: "options",
        about: "The options, over the whole window",
        catalogue: Catalogue {
            values: &[
                text("section.title", "Sound", "Title of the open section"),
                flag("section.sound", "true", "Sound is open"),
                flag("section.display", "false", "Display is open"),
                flag("section.graphics", "false", "Graphics is open"),
                flag("section.camera", "false", "Camera is open"),
            ],
            actions: &[],
            game_parts: &[part(
                "settings",
                [640.0, 1200.0],
                "The switches and sliders of the open section",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/options.json"),
    },
    Panel {
        name: "leaving",
        about: "The countdown before the character leaves the world",
        catalogue: Catalogue {
            values: &[
                flag("leaving.quitting", "true", "The game is being closed"),
                text(
                    "stays.seconds",
                    "5",
                    "Seconds a character stays in the world without its player",
                ),
            ],
            actions: &[],
            game_parts: &[],
        },
        built_in: include_str!("../../../assets/ui/panels/leaving.json"),
    },
    Panel {
        name: "login",
        about: "Log in",
        catalogue: Catalogue {
            values: &[
                flag("login.idle", "true", "Nothing is being waited for"),
                flag("login.busy", "false", "A login is under way"),
                text(
                    "login.progress",
                    "Connecting...",
                    "What is being waited for",
                ),
            ],
            actions: &[],
            game_parts: &[part(
                "fields",
                [460.0, 200.0],
                "User name, password and what went wrong",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/login.json"),
    },
    Panel {
        name: "register",
        about: "Create an account",
        catalogue: Catalogue {
            values: &[
                flag("login.idle", "true", "Nothing is being waited for"),
                flag("login.busy", "false", "A login is under way"),
                text(
                    "login.progress",
                    "Connecting...",
                    "What is being waited for",
                ),
            ],
            actions: &[],
            game_parts: &[part(
                "fields",
                [460.0, 300.0],
                "User name, the password twice and what went wrong",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/register.json"),
    },
    Panel {
        name: "characters",
        about: "Pick or create a character",
        catalogue: Catalogue {
            values: &[
                flag(
                    "characters.ready",
                    "true",
                    "A character is chosen and nothing is being waited for",
                ),
                text(
                    "characters.waiting",
                    "Loading...",
                    "What is being waited for, or nothing",
                ),
            ],
            actions: &[],
            game_parts: &[part(
                "list",
                [460.0, 340.0],
                "The characters, the field for a new one and what went wrong",
            )],
        },
        built_in: include_str!("../../../assets/ui/panels/characters.json"),
    },
];

const fn part(name: &'static str, size: [f32; 2], about: &'static str) -> GamePart {
    GamePart { name, size, about }
}

pub fn find(name: &str) -> Option<&'static Panel> {
    PANELS.iter().find(|panel| panel.name == name)
}

/// The panels that are on the screen now. A panel is read from its file when
/// it is first shown and forgotten when a frame goes by without it.
pub struct Library {
    folder: Option<PathBuf>,
    /// With the frame in which each was last shown.
    open: HashMap<&'static str, (ScreenFile, u64)>,
    /// What [`Self::news`] has said about each.
    said: HashMap<&'static str, String>,
}

impl Library {
    /// `folder`: where the files are; without it the panels are those that
    /// come with the program.
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            open: HashMap::new(),
            said: HashMap::new(),
        }
    }

    /// With the folder of the game, found like its other files.
    pub fn located() -> Self {
        Self::new(locate(FOLDER))
    }

    /// The panel, for showing it in the frame with this number: reads it if
    /// it is not open, reads it again if its file has changed. `None`: the
    /// game has no such panel.
    pub fn open(&mut self, name: &str, frame: u64) -> Option<Arc<Screen>> {
        let panel = find(name)?;
        let folder = &self.folder;
        let (file, shown) = self.open.entry(panel.name).or_insert_with(|| {
            let path = folder
                .as_ref()
                .map(|f| f.join(format!("{}.json", panel.name)));
            let file = ScreenFile::open(path.filter(|p| vfs::exists(p)), panel.built_in());
            (file, frame)
        });
        *shown = frame;
        file.refresh();
        Some(file.shared())
    }

    /// What is wrong with a panel that is open, such as a component that is missing. Said
    /// once, and again when it is something else.
    pub fn news(&mut self, name: &str) -> Option<String> {
        let (name, (file, _)) = self.open.get_key_value(name)?;
        let Some(problem) = &file.problem else {
            self.said.remove(name);
            return None;
        };
        let known = self.said.insert(name, problem.clone());
        (known.as_ref() != Some(problem)).then(|| problem.clone())
    }

    /// Forgets the panels that were not shown in the frame before this one.
    pub fn sweep(&mut self, frame: u64) {
        self.open.retain(|_, (_, shown)| *shown + 1 >= frame);
    }

    pub fn is_open(&self, name: &str) -> bool {
        self.open.contains_key(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_panels_are_sound() {
        for panel in PANELS {
            let screen = panel.built_in();
            assert_eq!(screen.name, panel.name);
            assert_eq!(screen.problems(), Vec::<String>::new(), "{}", panel.name);
            // With its components: the actions of buttons are set on their instances.
            let shown = crate::Components::located().expand(&screen);
            assert_eq!(shown.problems(), Vec::<String>::new(), "{}", panel.name);
            let unknown = panel.catalogue.unknown(&shown);
            assert_eq!(unknown, Vec::<String>::new(), "{}", panel.name);
            let scripts = crate::script::problems(&shown, true);
            assert_eq!(scripts, Vec::<String>::new(), "{}", panel.name);
            assert_eq!(
                screen.to_text().replace("\r\n", "\n"),
                panel.built_in.replace("\r\n", "\n"),
                "{} is not as the editor would save it",
                panel.name
            );
        }
    }

    #[test]
    fn a_panel_is_only_kept_while_it_is_open() {
        let mut library = Library::new(None);
        assert!(!library.is_open("death"));
        let name = library.open("death", 1).map(|s| s.name.clone());
        assert_eq!(name.as_deref(), Some("death"));
        library.sweep(2);
        assert!(library.is_open("death"), "it was shown in the last frame");
        library.sweep(3);
        assert!(!library.is_open("death"));
        assert!(library.open("no such panel", 3).is_none());
    }
}
