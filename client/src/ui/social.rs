//! Friends, party and guild.

use engine::egui::{self, Button, RichText, ScrollArea, TextEdit, Ui};
use interface::Values;
use protocol::{GroupView, MemberView, SocialRequest};

use super::{theme, window, Action, Dock};
use crate::client::whisper_to;
use crate::game::World;
use crate::social::Social;
use crate::text;

const LIST_HEIGHT: f32 = 380.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Friends,
    Party,
    Guild,
}

#[derive(Default)]
pub struct SocialWindow {
    pub tab: Tab,
    /// Name typed on each tab.
    friend: String,
    party: String,
    guild: String,
    /// Leaving the guild has been asked for once; until when a second click
    /// means it.
    leaving: Option<f64>,
}

impl SocialWindow {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        world: &World,
        social: &Social,
        now: f64,
        actions: &mut Vec<Action>,
    ) {
        let values = Values::new()
            .flag("tab.friends", self.tab == Tab::Friends)
            .flag("tab.party", self.tab == Tab::Party)
            .flag("tab.guild", self.tab == Tab::Guild);
        let clicked = window::show(ctx, "social", &values, |ui, part| {
            if part.part != "lists" {
                return;
            }
            if !social.known {
                theme::note(ui, "The lists have not arrived from the server yet.");
            }
            match self.tab {
                Tab::Friends => self.friends(ui, world, social, actions),
                Tab::Party => self.party(ui, world, social, actions),
                Tab::Guild => self.guild(ui, world, social, now, actions),
            }
        });
        let script: interface::script::Social = window::script(ctx, "social");
        if script.close.clicked(&clicked) {
            actions.push(Action::Toggle(Dock::Social));
        }
        let tabs = [
            (&script.friends, Tab::Friends),
            (&script.party, Tab::Party),
            (&script.guild, Tab::Guild),
        ];
        for (button, tab) in tabs {
            if button.clicked(&clicked) {
                self.tab = tab;
            }
        }
    }

    fn friends(&mut self, ui: &mut Ui, world: &World, social: &Social, out: &mut Vec<Action>) {
        name_row(ui, &mut self.friend, "Player name", |ui, name| {
            if ui.button("Add").clicked() {
                let name = name.to_owned();
                out.push(Action::Social(SocialRequest::FriendAdd { name }));
                return true;
            }
            let ignore = ui.button("Ignore").on_hover_text("Hide what they write");
            if ignore.clicked() {
                let name = name.to_owned();
                out.push(Action::Social(SocialRequest::IgnoreAdd { name }));
                return true;
            }
            false
        });
        list(ui, |ui| {
            if social.state.friends.is_empty() {
                theme::note(ui, "No friends on the list yet. Type a name and press Add.");
            }
            for friend in &social.state.friends {
                ui.horizontal(|ui| {
                    who(ui, world, friend, false);
                    theme::right(ui, |ui| {
                        let name = || friend.name.clone();
                        if small(ui, "Remove") {
                            out.push(Action::Social(SocialRequest::FriendRemove { name: name() }));
                        }
                        if friend.online {
                            if small(ui, "Invite") {
                                let invite = SocialRequest::PartyInvite { name: name() };
                                out.push(Action::Social(invite));
                            }
                            if small(ui, "Whisper") {
                                out.push(whisper_to(&friend.name));
                            }
                        }
                    });
                });
            }
            if !social.state.ignores.is_empty() {
                ui.add_space(6.0);
                theme::caption(ui, "Ignored");
            }
            for name in &social.state.ignores {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).size(17.0).color(theme::MUTED));
                    theme::right(ui, |ui| {
                        if small(ui, "Stop ignoring") {
                            let name = name.clone();
                            out.push(Action::Social(SocialRequest::IgnoreRemove { name }));
                        }
                    });
                });
            }
        });
    }

    fn party(&mut self, ui: &mut Ui, world: &World, social: &Social, out: &mut Vec<Action>) {
        let party = social.state.party.as_ref();
        if party.is_none_or(|p| social.leads(p)) {
            invite_row(ui, &mut self.party, out, |name| {
                SocialRequest::PartyInvite { name }
            });
        }
        let Some(party) = party else {
            theme::note(
                ui,
                "You are not in a party. Invite someone to start one: party members \
                 share experience when they fight close together.",
            );
            return;
        };
        members(ui, world, social, party, out, |name| {
            SocialRequest::PartyKick { name }
        });
        if ui.button("Leave the party").clicked() {
            out.push(Action::Social(SocialRequest::PartyLeave));
        }
    }

    fn guild(
        &mut self,
        ui: &mut Ui,
        world: &World,
        social: &Social,
        now: f64,
        out: &mut Vec<Action>,
    ) {
        let Some(guild) = &social.state.guild else {
            theme::note(
                ui,
                "You are not in a guild. Found your own, or ask for an invitation.",
            );
            name_row(ui, &mut self.guild, "Guild name", |ui, name| {
                let clicked = ui.button("Found").clicked();
                if clicked {
                    let name = name.to_owned();
                    out.push(Action::Social(SocialRequest::GuildCreate { name }));
                }
                clicked
            });
            theme::note(ui, &format!("Names have {}.", text::guild_name_rule()));
            return;
        };
        let font = theme::display(ui.ctx(), 21.0);
        ui.label(RichText::new(&guild.name).font(font).color(theme::GAIN));
        if social.leads(guild) {
            invite_row(ui, &mut self.guild, out, |name| {
                SocialRequest::GuildInvite { name }
            });
        }
        members(ui, world, social, guild, out, |name| {
            SocialRequest::GuildKick { name }
        });
        self.leaving = self.leaving.filter(|until| now < *until);
        let label = if self.leaving.is_some() {
            "Really leave? Click again"
        } else {
            "Leave the guild"
        };
        if ui.button(label).clicked() {
            if self.leaving.take().is_some() {
                out.push(Action::Social(SocialRequest::GuildLeave));
            } else {
                self.leaving = Some(now + 4.0);
            }
        }
    }
}

fn invite_row(
    ui: &mut Ui,
    typed: &mut String,
    out: &mut Vec<Action>,
    request: impl Fn(String) -> SocialRequest,
) {
    name_row(ui, typed, "Player name", |ui, name| {
        let clicked = ui.button("Invite").clicked();
        if clicked {
            out.push(Action::Social(request(name.to_owned())));
        }
        clicked
    });
}

/// A text field and buttons that work once something is typed. The field is
/// emptied when `buttons` returns true.
fn name_row(
    ui: &mut Ui,
    typed: &mut String,
    hint: &str,
    buttons: impl FnOnce(&mut Ui, &str) -> bool,
) {
    ui.horizontal(|ui| {
        let field = TextEdit::singleline(typed)
            .id_salt(hint)
            .hint_text(hint)
            .char_limit(32)
            .desired_width(190.0);
        ui.add(field);
        let name = typed.trim().to_owned();
        let used = ui
            .add_enabled_ui(!name.is_empty(), |ui| buttons(ui, &name))
            .inner;
        if used {
            typed.clear();
        }
    });
}

fn members(
    ui: &mut Ui,
    world: &World,
    social: &Social,
    group: &GroupView,
    out: &mut Vec<Action>,
    kick: impl Fn(String) -> SocialRequest,
) {
    let leading = social.leads(group);
    let count = format!("{} members", group.members.len());
    theme::note(ui, &count);
    list(ui, |ui| {
        for member in &group.members {
            let me = member.name.eq_ignore_ascii_case(social.me());
            ui.horizontal(|ui| {
                who(ui, world, member, member.name == group.leader);
                theme::right(ui, |ui| {
                    if me {
                        return theme::note(ui, "You");
                    }
                    if leading && small(ui, "Remove") {
                        out.push(Action::Social(kick(member.name.clone())));
                    }
                    if member.online && small(ui, "Whisper") {
                        out.push(whisper_to(&member.name));
                    }
                });
            });
        }
    });
}

fn list(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .max_height(LIST_HEIGHT)
        .min_scrolled_height(LIST_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, add);
}

fn small(ui: &mut Ui, text: &str) -> bool {
    let button = Button::new(RichText::new(text).size(theme::TINY)).small();
    ui.add(button).clicked()
}

/// Name, whether they lead, and where they are.
fn who(ui: &mut Ui, world: &World, member: &MemberView, leads: bool) {
    let color = if member.online {
        theme::PLAYER_NAME
    } else {
        theme::MUTED
    };
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        let name = if leads {
            format!("{} (leader)", member.name)
        } else {
            member.name.clone()
        };
        ui.label(RichText::new(name).size(17.0).color(color));
        let place = whereabouts(world, member);
        ui.label(RichText::new(place).size(theme::TINY).color(theme::MUTED));
    });
}

pub fn whereabouts(world: &World, member: &MemberView) -> String {
    match &member.map {
        _ if !member.online => "Offline".to_owned(),
        Some(map) => {
            let known = world.data.maps.get(map);
            known.map_or_else(|| map.clone(), |m| m.name.clone())
        }
        None => "Online".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::world;

    #[test]
    fn where_someone_is() {
        let member = |online, map: Option<&str>| MemberView {
            name: "Bob".into(),
            online,
            map: map.map(str::to_owned),
        };
        let world = world();
        assert_eq!(whereabouts(&world, &member(false, None)), "Offline");
        assert_eq!(whereabouts(&world, &member(true, None)), "Online");
        let town = &world.data.maps["town"].name;
        assert_eq!(&whereabouts(&world, &member(true, Some("town"))), town);
        assert_eq!(whereabouts(&world, &member(true, Some("moon"))), "moon");
    }
}
