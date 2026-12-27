//! Scripts: code of the game that works with elements of a screen it does
//! not know by name. A script says which elements it needs (its slots); in
//! the editor it is put on an element and the elements are dragged into the
//! slots. The screen file keeps which element is in which slot, and the code
//! asks its slots: was this button clicked, show this text.
//!
//! A script is declared with [`script!`](crate::script!) at the end of this
//! file, where the editor and the client both find it. What it does is code
//! of the client.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::screen::{join, Element, Kind, Screen};

/// What kind of element a slot takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    Button,
    Text,
    Image,
    Bar,
    /// Any element.
    Any,
}

impl Script {
    /// The name the editor shows: the last part of the path.
    pub fn title(&self) -> &'static str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }
}

impl Wants {
    pub fn label(self) -> &'static str {
        match self {
            Self::Button => "a button",
            Self::Text => "a text",
            Self::Image => "an image",
            Self::Bar => "a bar",
            Self::Any => "any element",
        }
    }

    pub fn fits(self, kind: &Kind) -> bool {
        match self {
            Self::Button => matches!(kind, Kind::Button { .. }),
            Self::Text => matches!(kind, Kind::Text { .. }),
            Self::Image => matches!(kind, Kind::Image { .. }),
            Self::Bar => matches!(kind, Kind::Bar { .. }),
            Self::Any => true,
        }
    }
}

/// An element a script needs.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub name: &'static str,
    pub wants: Wants,
    pub about: &'static str,
}

/// A script as the game declares it.
#[derive(Clone, Copy, Debug)]
pub struct Script {
    /// What screen files call it. It stays when the script is moved.
    pub name: &'static str,
    /// Where the editor lists it and under which name: folders and the name,
    /// as in `Popup/DeathView`.
    pub path: &'static str,
    pub about: &'static str,
    pub slots: &'static [Slot],
}

/// A script on an element of a screen, as the file has it: its name and
/// which element is in which slot, by reference.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Attached {
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refs: BTreeMap<String, String>,
}

/// The script of this name.
pub fn find(name: &str) -> Option<&'static Script> {
    SCRIPTS.iter().find(|script| script.name == name)
}

/// The element that a slot means when `reference` is in it: the element
/// itself if it is of the kind, else the first of the kind in it. So the
/// instance of a button component can be put where a button is wanted.
/// `screen` has the elements of its components (see
/// [`crate::component::expand`]).
pub fn resolve(screen: &Screen, reference: &str, wants: Wants) -> Option<String> {
    fn first(element: &Element, reference: &str, wants: Wants) -> Option<String> {
        if wants.fits(&element.kind) {
            return Some(reference.to_owned());
        }
        element
            .children
            .iter()
            .find_map(|child| first(child, &join(reference, &child.name), wants))
    }
    first(screen.find(reference)?, reference, wants)
}

/// Every script on the screen, with the reference of the element it is on.
pub fn attached(screen: &Screen) -> Vec<(String, &Attached)> {
    fn walk<'a>(elements: &'a [Element], parent: &str, all: &mut Vec<(String, &'a Attached)>) {
        for element in elements {
            let reference = join(parent, &element.name);
            if let Some(attached) = &element.script {
                all.push((reference.clone(), attached));
            }
            walk(&element.children, &reference, all);
        }
    }
    let mut all = Vec::new();
    walk(&screen.elements, "", &mut all);
    all
}

/// What is wrong with the scripts of a screen that has the elements of its
/// components. `whole`: it is a screen of the game and not a component, so
/// a button that nothing listens to is a mistake.
pub fn problems(screen: &Screen, whole: bool) -> Vec<String> {
    let mut problems = Vec::new();
    let mut heard = Vec::new();
    for (on, attached) in attached(screen) {
        let Some(script) = find(&attached.name) else {
            problems.push(format!(
                "{on}: the game has no script \"{}\"",
                attached.name
            ));
            continue;
        };
        for slot in script.slots {
            let what = format!("{on}: the slot \"{}\" of {}", slot.name, script.name);
            match attached.refs.get(slot.name) {
                None => problems.push(format!("{what} is empty")),
                Some(reference) if screen.find(reference).is_none() => {
                    problems.push(format!(
                        "{what} holds \"{reference}\", which does not exist"
                    ));
                }
                Some(reference) => match resolve(screen, reference, slot.wants) {
                    Some(found) => heard.push(found),
                    None => problems.push(format!(
                        "{what} wants {}, and \"{reference}\" neither is nor holds one",
                        slot.wants.label()
                    )),
                },
            }
        }
        for name in attached.refs.keys() {
            if !script.slots.iter().any(|slot| slot.name == name) {
                problems.push(format!("{on}: {} has no slot \"{name}\"", script.name));
            }
        }
    }
    if whole {
        for reference in screen.references() {
            let silent = matches!(
                screen.find(&reference).map(|e| &e.kind),
                Some(Kind::Button { action, .. }) if action.is_empty()
            );
            if silent && !heard.contains(&reference) {
                problems.push(format!(
                    "{reference}: the button does nothing: it has no action and is in no slot of a script"
                ));
            }
        }
    }
    problems
}

/// A script on a screen, for [`Bound::bind`].
pub struct Found<'a> {
    pub screen: &'a Screen,
    pub attached: &'a Attached,
}

impl Found<'_> {
    /// The reference of the element a slot means; `None`: it is empty or
    /// what is in it does not fit.
    pub fn slot(&self, name: &str, wants: Wants) -> Option<String> {
        resolve(self.screen, self.attached.refs.get(name)?, wants)
    }
}

/// What a slot is to the code: the element in it, or nothing.
pub trait Handle {
    const WANTS: Wants;
    fn of(reference: Option<String>) -> Self;
}

macro_rules! handles {
    ($($(#[$about:meta])* $name:ident;)*) => {$(
        $(#[$about])*
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct $name(Option<String>);

        impl Handle for $name {
            const WANTS: Wants = Wants::$name;

            fn of(reference: Option<String>) -> Self {
                Self(reference)
            }
        }

        impl $name {
            /// The reference of the element; `None`: the slot is empty.
            pub fn reference(&self) -> Option<&str> {
                self.0.as_deref()
            }
        }
    )*};
}

handles! {
    /// A button in a slot.
    Button;
    /// A text in a slot. [`crate::Values::put`] says what it shows.
    Text;
    /// An image in a slot.
    Image;
    /// A bar in a slot.
    Bar;
    /// Any element in a slot.
    Any;
}

impl Button {
    /// It was clicked in this frame. `clicked` is
    /// [`Drawn::clicked`](crate::Drawn).
    pub fn clicked(&self, clicked: &[String]) -> bool {
        self.0.as_ref().is_some_and(|own| clicked.contains(own))
    }
}

/// A script with its slots filled from a screen. Made by
/// [`script!`](crate::script!).
pub trait Bound: Sized {
    const SCRIPT: Script;

    fn bind(found: &Found) -> Self;

    /// The script as it is on the screen, which has the elements of its
    /// components; `None`: it is on no element. Of several, the first.
    fn of(screen: &Screen) -> Option<Self> {
        Self::all(screen).into_iter().next()
    }

    /// Every one on the screen, each with the reference of its element: for
    /// a script in a component that has many instances.
    fn all(screen: &Screen) -> Vec<Self> {
        attached(screen)
            .into_iter()
            .filter(|(_, attached)| attached.name == Self::SCRIPT.name)
            .map(|(_, attached)| Self::bind(&Found { screen, attached }))
            .collect()
    }
}

/// Declares a script: a struct with a field for every slot.
///
/// ```ignore
/// script! {
///     /// Asks before the character is deleted.
///     pub struct Deleting = "deleting" at "Popup/DeletingView",
///         "Asks before a character is deleted" {
///         yes: Button, "Deletes the character";
///         name: Text, "The name of the character";
///     }
/// }
/// ```
///
/// `"deleting"` is what screen files call the script. `at` says where the
/// editor lists it and under which name, with folders; without it the editor
/// lists it by the first name. A new script is also added to [`SCRIPTS`], so
/// that the editor offers it.
#[macro_export]
macro_rules! script {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident = $key:literal $(at $path:literal)?, $about:literal {
            $($slot:ident: $wants:ident, $slot_about:literal;)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        $vis struct $name {
            $(pub $slot: $crate::script::$wants,)*
        }

        impl $crate::script::Bound for $name {
            const SCRIPT: $crate::script::Script = $crate::script::Script {
                name: $key,
                path: $crate::__script_path!($key $(, $path)?),
                about: $about,
                slots: &[$($crate::script::Slot {
                    name: stringify!($slot),
                    wants: <$crate::script::$wants as $crate::script::Handle>::WANTS,
                    about: $slot_about,
                },)*],
            };

            fn bind(found: &$crate::script::Found) -> Self {
                Self {
                    $($slot: {
                        let wants = <$crate::script::$wants as $crate::script::Handle>::WANTS;
                        $crate::script::Handle::of(found.slot(stringify!($slot), wants))
                    },)*
                }
            }
        }
    };
}

/// The path of a script: the one given, else its name.
#[doc(hidden)]
#[macro_export]
macro_rules! __script_path {
    ($key:literal) => {
        $key
    };
    ($key:literal, $path:literal) => {
        $path
    };
}

// The scripts of the game.

script! {
    /// The countdown before the character leaves the world.
    pub struct Leaving = "leaving" at "Popup/LeavingView",
        "The countdown before the character leaves the world" {
        title: Text, "Where to, and in how many seconds";
        cancel: Button, "Stops leaving";
        quit_now: Button, "Closes the game at once";
    }
}

script! {
    /// A question to another player that waits for its answer.
    pub struct Asking = "asking" at "Popup/AskingView",
        "A question to another player that waits for its answer" {
        cancel: Button, "Takes the question back";
    }
}

script! {
    /// The characters of the account.
    pub struct Characters = "characters" at "Account/CharactersView",
        "The characters of the account" {
        enter: Button, "Enters the world with the chosen character";
        logout: Button, "Back to the login";
    }
}

script! {
    /// Shown while the character is dead.
    pub struct Death = "death" at "Popup/DeathView",
        "Shown while the character is dead" {
        respawn: Button, "Brings the character back to life in the town";
    }
}

script! {
    /// A conversation with somebody.
    pub struct Dialogue = "dialogue" at "Window/DialogueView",
        "A conversation with somebody" {
        go_on: Button, "Goes on after a line";
        leave: Button, "Ends the conversation";
    }
}

script! {
    /// Asks before an item is destroyed.
    pub struct Destroy = "destroy" at "Popup/DestroyView",
        "Asks before an item is destroyed" {
        destroy: Button, "Destroys the item for good";
        keep: Button, "Closes the question";
    }
}

script! {
    /// The keys and what there is to do.
    pub struct Help = "help" at "Window/HelpView",
        "The keys and what there is to do" {
        close: Button, "Closes the window";
    }
}

script! {
    /// The bag and what is worn.
    pub struct Inventory = "inventory" at "Window/InventoryView",
        "The bag and what is worn" {
        close: Button, "Closes the window";
    }
}

script! {
    /// An invitation of another player.
    pub struct Invitation = "invitation" at "Popup/InvitationView",
        "An invitation of another player" {
        accept: Button, "Accepts the invitation";
        decline: Button, "Declines the invitation";
    }
}

script! {
    /// Logging in and creating an account.
    pub struct Login = "login" at "Account/LoginView",
        "Logging in and creating an account" {
        submit: Button, "Sends what was typed";
        other: Button, "To the other of the two: creating an account or logging in";
        cancel: Button, "Stops logging in";
    }
}

script! {
    /// The whole map where the character is.
    pub struct Map = "map" at "Window/MapView",
        "The whole map where the character is" {
        close: Button, "Closes the window";
    }
}

script! {
    /// The menu of the game.
    pub struct Menu = "menu" at "Menu/MenuView",
        "The menu of the game" {
        resume: Button, "Closes the menu";
        options: Button, "Opens the options";
        logout: Button, "Leaves to the login";
        characters: Button, "Leaves to the character selection";
        quit: Button, "Leaves and closes the game";
    }
}

script! {
    /// The options and their sections.
    pub struct Options = "options" at "Menu/OptionsView",
        "The options and their sections" {
        back: Button, "Back to the menu";
        sound: Button, "Opens the sound options";
        display: Button, "Opens the display options";
        graphics: Button, "Opens the graphics options";
        camera: Button, "Opens the camera options";
    }
}

script! {
    /// The quests of the character.
    pub struct Quests = "quests" at "Window/QuestsView",
        "The quests of the character" {
        close: Button, "Closes the window";
    }
}

script! {
    /// Buying from and selling to a merchant.
    pub struct Shop = "shop" at "Window/ShopView",
        "Buying from and selling to a merchant" {
        close: Button, "Closes the window";
        buy: Button, "Shows the goods of the merchant";
        sell: Button, "Shows what can be sold";
    }
}

script! {
    /// Friends, party and guild.
    pub struct Social = "social" at "Window/SocialView",
        "Friends, party and guild" {
        close: Button, "Closes the window";
        friends: Button, "Shows the friends";
        party: Button, "Shows the party";
        guild: Button, "Shows the guild";
    }
}

script! {
    /// A trade with another player.
    pub struct Trade = "trade" at "Window/TradeView",
        "A trade with another player" {
        confirm: Button, "Confirms the offers as they are shown";
        cancel: Button, "Ends the trade";
    }
}

script! {
    /// How a trade ended.
    pub struct TradeEnded = "trade_ended" at "Popup/TradeEndedView",
        "How a trade ended" {
        dismiss: Button, "Closes the window";
    }
}

script! {
    /// The screen in the world.
    pub struct Hud = "hud" at "World/HudView",
        "The screen in the world" {
        help: Button, "Opens the help";
        menu: Button, "Opens the menu";
    }
}

/// Every script the game has.
pub const SCRIPTS: &[Script] = &[
    Asking::SCRIPT,
    Characters::SCRIPT,
    Death::SCRIPT,
    Destroy::SCRIPT,
    Dialogue::SCRIPT,
    Help::SCRIPT,
    Hud::SCRIPT,
    Inventory::SCRIPT,
    Invitation::SCRIPT,
    Leaving::SCRIPT,
    Login::SCRIPT,
    Map::SCRIPT,
    Menu::SCRIPT,
    Options::SCRIPT,
    Quests::SCRIPT,
    Shop::SCRIPT,
    Social::SCRIPT,
    Trade::SCRIPT,
    TradeEnded::SCRIPT,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{built_in, built_in_named, expand};

    fn screen() -> Screen {
        let mut notice = Element::image("notice", [400.0, 200.0], "panel");
        let title = Kind::Text {
            text: "Quitting in 4 s".to_owned(),
            text_size: 20.0,
            color: crate::Tint::White,
            font: crate::Font::Body,
            align: crate::Anchor::Center,
            shadow: false,
            wrap: false,
        };
        let cancel = built_in_named("main_button").unwrap().instance("cancel");
        let now = built_in_named("button").unwrap().instance("now");
        notice.children = vec![Element::new("title", [300.0, 30.0], title), cancel, now];
        let refs = [
            ("title", "notice/title"),
            ("cancel", "notice/cancel"),
            ("quit_now", "notice/now"),
        ];
        notice.script = Some(Attached {
            name: "leaving".to_owned(),
            refs: refs
                .map(|(slot, to)| (slot.to_owned(), to.to_owned()))
                .into(),
        });
        Screen {
            name: "test".to_owned(),
            elements: vec![notice],
        }
    }

    #[test]
    fn a_script_finds_the_elements_in_its_slots() {
        let stored = screen();
        assert_eq!(Screen::parse(&stored.to_text()).unwrap(), stored);
        let shown = expand(&stored, &mut built_in);
        assert_eq!(problems(&shown, true), Vec::<String>::new());
        let leaving = Leaving::of(&shown).unwrap();
        assert_eq!(Leaving::SCRIPT.path, "Popup/LeavingView");
        assert_eq!(Leaving::SCRIPT.title(), "LeavingView");
        assert_eq!(find("leaving").unwrap().name, "leaving");
        assert_eq!(leaving.title.reference(), Some("notice/title"));
        // The instance of a button component stands for the button in it.
        assert_eq!(leaving.cancel.reference(), Some("notice/cancel/button"));
        assert!(leaving.cancel.clicked(&["notice/cancel/button".to_owned()]));
        assert!(!leaving
            .quit_now
            .clicked(&["notice/cancel/button".to_owned()]));
        // Without the script on the screen nothing is clicked and nothing breaks.
        assert!(!Leaving::default().cancel.clicked(&["x".to_owned()]));
    }

    #[test]
    fn slots_follow_a_renamed_element() {
        let mut stored = screen();
        stored.rename("notice/cancel", "stay");
        let refs = &stored.elements[0].script.as_ref().unwrap().refs;
        assert_eq!(refs["cancel"], "notice/stay");
    }

    #[test]
    fn what_does_not_fit_a_slot_is_a_problem() {
        let mut stored = screen();
        let refs = &mut stored.elements[0].script.as_mut().unwrap().refs;
        refs.insert("cancel".to_owned(), "notice/title".to_owned());
        refs.insert("quit_now".to_owned(), "notice/gone".to_owned());
        refs.remove("title");
        refs.insert("more".to_owned(), "notice".to_owned());
        let shown = expand(&stored, &mut built_in);
        let problems = problems(&shown, true);
        let has = |part: &str| problems.iter().any(|p| p.contains(part));
        assert!(has("\"title\" of leaving is empty"), "{problems:?}");
        assert!(has("wants a button"), "{problems:?}");
        assert!(has("does not exist"), "{problems:?}");
        assert!(has("no slot \"more\""), "{problems:?}");
        // The buttons are in no slot any more.
        assert!(
            has("notice/cancel/button: the button does nothing"),
            "{problems:?}"
        );
        assert!(!has("notice/cancel/button: the button does nothing") || !problems.is_empty());
        // In a component a button may wait for its screen.
        assert!(!super::problems(&shown, false)
            .iter()
            .any(|p| p.contains("does nothing")));
    }
}
