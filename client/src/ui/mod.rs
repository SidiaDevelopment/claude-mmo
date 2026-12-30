//! The user interface. Every panel reads state and returns or pushes
//! [`Action`]s; [`crate::client`] carries them out. A new panel is a new
//! module.

pub mod characters;
pub mod chat;
pub mod dialogue;
pub mod help;
pub mod hud;
pub mod icons;
pub mod inventory;
pub mod leaving;
pub mod login;
pub mod menu;
pub mod minimap;
pub mod performance;
pub mod prompts;
pub mod quests;
pub mod scene_options;
pub mod shop;
pub mod sky;
pub mod social;
pub mod theme;
pub mod tracker;
pub mod trade;
pub mod weather;
pub mod window;

use engine::egui;
use protocol::{ChatChannel, EntityId, ItemRequest, SocialRequest};
use uuid::Uuid;

use crate::game::inventory::Potion;
use crate::game::{Destination, World};
use crate::net::Mode;
use crate::social::Social;

/// What the player wants, from a button, a key or a script.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    LogIn {
        username: String,
        password: String,
        mode: Mode,
        /// Also from the next start on.
        stay: bool,
    },
    /// With the key that is kept on this computer.
    LogInAgain,
    /// Stop logging in, or log out.
    Disconnect,
    CreateCharacter(String),
    EnterWorld(Uuid),
    /// Opens a page of the menu, or closes the menu.
    Menu(Option<menu::Page>),
    /// Starts the countdown; the server decides when it is over.
    Leave(Destination),
    StayInWorld,
    /// Closes the client without a countdown.
    QuitNow,
    ToggleAttack,
    UseSkill(usize),
    /// Pick up loot, talk to somebody, or close the shop.
    Interact,
    UsePotion(Potion),
    Respawn,
    Item(ItemRequest),
    /// The shop opens at the end of what the merchant says.
    OpenShop(EntityId),
    TalkTo(EntityId),
    /// After a line.
    TalkOn,
    /// One of the answers, from 0.
    TalkChoose(u8),
    TalkLeave,
    /// To somebody of the party who has begun a quest.
    QuestAnswer {
        story: protocol::StoryId,
        accept: bool,
    },
    CloseShop,
    Buy {
        item: protocol::ItemId,
        quantity: u16,
    },
    Sell {
        item: Uuid,
        quantity: u16,
    },
    TradeInvite(EntityId),
    TradeAnswer {
        from: EntityId,
        accept: bool,
    },
    /// Into the offer, or out of it.
    TradeToggle(Uuid),
    TradeGold(u64),
    /// Version of the offers that were on the screen.
    TradeConfirm(u32),
    TradeCancel,
    /// Close the summary of a finished trade.
    TradeDismiss,
    Social(SocialRequest),
    /// A line typed into the chat.
    Say(String),
    SetChannel(ChatChannel),
    Toggle(Dock),
}

impl Action {
    /// While the character is leaving the world, it can only stay after all, or
    /// be left alone there.
    pub fn allowed_while_leaving(&self) -> bool {
        matches!(self, Self::StayInWorld | Self::QuitNow)
    }
}

/// What is shown at the right edge. One at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dock {
    Help,
    Inventory,
    Social,
    Quests,
    Map,
}

/// Width of the frames at the left that windows leave free.
const LEFT_FRAMES: f32 = 412.0;
/// What a window beside the dock takes from the right edge, dock included.
const TWO_WINDOWS: f32 = 1030.0;

/// Middle of what a window beside the dock leaves free, as a part of half the
/// width: 0 is the middle, 1 the left edge.
pub fn free_middle(width: f32) -> f32 {
    ((TWO_WINDOWS - LEFT_FRAMES) / width.max(1.0)).clamp(0.0, 0.6)
}

/// All windows in the world. They stay as they are when the map changes.
#[derive(Default)]
pub struct Panels {
    pub dock: Option<Dock>,
    pub inventory: inventory::InventoryWindow,
    pub shop: shop::ShopWindow,
    pub trade: trade::TradeWindow,
    pub social: social::SocialWindow,
    pub chat: chat::ChatWindow,
    /// In front of everything else.
    pub menu: Option<menu::Page>,
}

impl Panels {
    pub fn new() -> Self {
        Self {
            dock: Some(Dock::Help),
            ..Self::default()
        }
    }

    pub fn toggle(&mut self, dock: Dock) {
        self.show(if self.dock == Some(dock) {
            None
        } else {
            Some(dock)
        });
    }

    pub fn show(&mut self, dock: Option<Dock>) {
        self.dock = dock;
        self.inventory.reset();
    }

    /// The bag belongs next to a shop and a trade.
    pub fn need_inventory(&mut self) {
        if self.dock != Some(Dock::Inventory) {
            self.show(Some(Dock::Inventory));
        }
    }

    /// Esc: stops leaving, else closes the topmost thing, else clears the
    /// target, else opens the menu. A trade stays open; it has its own button.
    pub fn escape(&mut self, world: &mut World) {
        if world.stay() {
            return;
        }
        if let Some(page) = self.menu {
            self.menu = page.back();
        } else if self.close_one(world) {
        } else if world.target().is_some() {
            world.select(None);
        } else if world.trade.open.is_none() {
            self.menu = Some(menu::Page::Main);
        }
    }

    /// Closes the topmost window. False if nothing was open.
    fn close_one(&mut self, world: &mut World) -> bool {
        if self.inventory.close_one() {
            return true;
        }
        if world.trade.ended.take().is_some() || world.shop.take().is_some() {
            return true;
        }
        self.dock.take().is_some()
    }

    /// The options page fills the window. Nothing else is drawn with it, except
    /// a countdown, which is in front of everything.
    pub fn only_options(&self, world: &World) -> bool {
        matches!(self.menu, Some(menu::Page::Options(_))) && world.leaving.is_none()
    }

    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        world: &World,
        social: &Social,
        settings: &mut menu::Settings,
        now: f64,
        actions: &mut Vec<Action>,
    ) {
        // A countdown may begin behind the menu: one that was asked for before
        // the last portal.
        if let Some(page) = self.menu.filter(|_| world.leaving.is_none()) {
            menu::show(ctx, page, settings, actions);
        }
        if self.only_options(world) {
            return;
        }
        match self.dock {
            Some(Dock::Help) => help::show(ctx, world.data.game.logout.seconds, actions),
            Some(Dock::Inventory) => self.inventory.show(ctx, world, actions),
            Some(Dock::Social) => self.social.show(ctx, world, social, now, actions),
            Some(Dock::Quests) => quests::show(ctx, world, actions),
            Some(Dock::Map) => minimap::window(ctx, world, social, now, actions),
            None => {}
        }
        self.trade.show(ctx, world, now, actions);
        self.shop.show(ctx, world, actions);
        prompts::show(ctx, world, social, now, actions);
        if !world.dead && world.leaving.is_none() {
            dialogue::show(ctx, world, actions);
        }
        self.chat.show(ctx, social, actions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{wolf, world};
    use menu::{Page, Section};

    #[test]
    fn escape_goes_from_the_front_to_the_menu() {
        let mut w = world();
        w.on_event(wolf(7, 1.0), 0.0);
        w.select(Some(EntityId(7)));
        let mut panels = Panels::new();
        panels.escape(&mut w);
        assert!(panels.dock.is_none() && w.target().is_some());
        panels.escape(&mut w);
        assert!(w.target().is_none() && panels.menu.is_none());
        panels.escape(&mut w);
        assert_eq!(panels.menu, Some(Page::Main));

        panels.menu = Some(Page::Options(Section::Sound));
        panels.dock = Some(Dock::Help);
        panels.escape(&mut w);
        assert_eq!(panels.menu, Some(Page::Main), "back from the options");
        panels.escape(&mut w);
        assert!(panels.menu.is_none() && panels.dock.is_some());

        panels.dock = None;
        w.leave(Destination::Login);
        panels.escape(&mut w);
        assert!(w.leaving.is_none() && panels.menu.is_none());
    }
}
