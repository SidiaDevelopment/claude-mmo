//! Pick or create a character.

use engine::egui::{self, Button, Key, RichText, TextEdit};
use gamedata::GameData;
use interface::Values;
use protocol::{CharacterSummary, WorldError, MAX_CHARACTERS_PER_ACCOUNT};
use uuid::Uuid;

use super::{theme, window, Action};
use crate::text;

/// The request the server is working on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    List,
    Create,
    Enter,
}

#[derive(Default)]
pub struct CharacterScreen {
    pub list: Vec<CharacterSummary>,
    pub selected: Option<Uuid>,
    pub waiting: Option<Waiting>,
    /// Why the last request failed or why the player left the world.
    pub message: Option<String>,
    new_name: String,
}

impl CharacterScreen {
    pub fn set_list(&mut self, list: Vec<CharacterSummary>) {
        self.waiting = None;
        if !list.iter().any(|c| Some(c.id) == self.selected) {
            self.selected = list.first().map(|c| c.id);
        }
        self.list = list;
    }

    /// Selects a character by name, as far as it exists.
    pub fn select(&mut self, name: &str) -> Option<Uuid> {
        let found = self.list.iter().find(|c| c.name.eq_ignore_ascii_case(name));
        let id = found.map(|c| c.id);
        self.selected = id.or(self.selected);
        self.message = id
            .is_none()
            .then(|| format!("There is no character named {name} in this account."));
        id
    }

    pub fn created(&mut self, character: CharacterSummary) {
        self.waiting = None;
        self.message = None;
        self.new_name.clear();
        self.selected = Some(character.id);
        self.list.push(character);
    }

    pub fn failed(&mut self, error: &WorldError) {
        self.waiting = None;
        self.message = Some(text::world_error(error));
    }

    pub fn show(&mut self, ctx: &egui::Context, data: &GameData) -> Option<Action> {
        let mut action = None;
        let idle = self.waiting.is_none();
        let waiting = match self.waiting {
            Some(Waiting::List) => "Loading...",
            Some(Waiting::Create) => "Creating...",
            Some(Waiting::Enter) => "Entering...",
            None => "",
        };
        let values = Values::new()
            .flag("characters.ready", idle && self.selected.is_some())
            .text("characters.waiting", waiting);
        let clicked = window::show(ctx, "characters", &values, |ui, part| {
            if part.component != "list" {
                return;
            }
            ui.add_enabled_ui(idle, |ui| {
                self.characters(ui, data, &mut action);
                if self.list.len() < MAX_CHARACTERS_PER_ACCOUNT {
                    self.creation(ui, &mut action);
                }
            });
            if let Some(message) = &self.message {
                ui.add_space(4.0);
                theme::problem(ui, message);
            }
        });
        for clicked in clicked {
            match (clicked.as_str(), self.selected) {
                ("enter", Some(id)) => action = Some(Action::EnterWorld(id)),
                ("enter", None) => {}
                ("logout", _) => action = Some(Action::Disconnect),
                (other, _) => window::unknown("characters", other),
            }
        }
        action
    }

    fn characters(&mut self, ui: &mut egui::Ui, data: &GameData, action: &mut Option<Action>) {
        if self.list.is_empty() && self.waiting != Some(Waiting::List) {
            ui.label("You have no characters yet. Create your first one below.");
        }
        for character in &self.list {
            let map = data.maps.get(&character.map).map(|m| m.name.as_str());
            let map = map.unwrap_or(&character.map);
            let selected = self.selected == Some(character.id);
            let button = Button::selectable(selected, RichText::new(&character.name).size(21.0))
                .right_text(RichText::new(map).color(theme::MUTED))
                .min_size(egui::vec2(ui.available_width(), 52.0));
            let response = ui.add(button);
            if response.clicked() {
                self.selected = Some(character.id);
            }
            if response.double_clicked() {
                *action = Some(Action::EnterWorld(character.id));
            }
        }
    }

    fn creation(&mut self, ui: &mut egui::Ui, action: &mut Option<Action>) {
        ui.add_space(8.0);
        theme::caption(ui, "New character");
        ui.horizontal(|ui| {
            let name = ui.add(
                TextEdit::singleline(&mut self.new_name)
                    .hint_text("Name")
                    .char_limit(protocol::MAX_NAME_LEN)
                    .desired_width(300.0)
                    .margin(egui::Margin::symmetric(10, 8)),
            );
            let enter = name.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.button("Create").clicked() || enter {
                let name = self.new_name.trim();
                if protocol::is_valid_name(name) {
                    self.message = None;
                    *action = Some(Action::CreateCharacter(name.to_owned()));
                } else {
                    self.message = Some(text::world_error(&WorldError::InvalidName));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(n: u128) -> CharacterSummary {
        CharacterSummary {
            id: Uuid::from_u128(n),
            name: format!("Hero{n}"),
            map: "meadow".into(),
        }
    }

    #[test]
    fn a_saved_character_is_found_or_missed() {
        let mut screen = CharacterScreen::default();
        screen.set_list(vec![character(1), character(2)]);
        let second = Some(Uuid::from_u128(2));
        assert_eq!(screen.select("hero2"), second);
        assert!(screen.selected == second && screen.message.is_none());
        assert_eq!(screen.select("Nobody"), None);
        assert!(screen.selected == second && screen.message.unwrap().contains("Nobody"));
    }

    #[test]
    fn selection_survives_a_new_list_and_follows_creation() {
        let mut screen = CharacterScreen::default();
        screen.set_list(vec![character(1), character(2)]);
        assert_eq!(screen.selected, Some(Uuid::from_u128(1)));
        screen.selected = Some(Uuid::from_u128(2));
        screen.set_list(vec![character(1), character(2)]);
        assert_eq!(screen.selected, Some(Uuid::from_u128(2)));
        screen.created(character(3));
        assert_eq!(screen.selected, Some(Uuid::from_u128(3)));
        screen.set_list(vec![]);
        assert_eq!(screen.selected, None);
    }
}
