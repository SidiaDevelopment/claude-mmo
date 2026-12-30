//! Everything that is known about a player, on its way to another core.
//!
//! What cannot travel is ended: a conversation, somebody who follows. What the keeper of items
//! and gold was asked, or will be, travels, and so does a trade.

use std::sync::Arc;

use gamedata::ids::AreaId;
use keeping::{Ask, ItemState};
use protocol::{EntityId, ItemId, ItemRequest, ShopRequest, StoryId, Vec3};
use rules::Item;
use serde::{Deserialize, Serialize};
use story::NodeId;
use uuid::Uuid;

use super::copies::PATIENCE;
use super::{Ghost, Shape};
use crate::sim::belongings::{Assets, Belongings, Kind, Request, Running};
use crate::sim::combat::{BlastState, Fighter};
use crate::sim::grid::GridEntry;
use crate::sim::hints::Hints;
use crate::sim::input::InputQueue;
use crate::sim::map::{Character, MapState, Player};
use crate::sim::offers::Offer;
use crate::sim::outbox::Session;
use crate::sim::stories::Recount;
use crate::sim::story_state::{Order, StoryState};
use crate::sim::trade::{DealCopy, Ended};
use crate::sim::wire;

/// Ticks for which what somebody was told elsewhere is remembered. Longer than any packet is on
/// its way.
const REMEMBER: u32 = 40;

/// Something that waits for its turn, or for the answer of the keeper.
#[derive(Debug, Serialize, Deserialize)]
enum Asked {
    Item { req: u32, op: ItemRequest },
    Shop { req: u32, op: ShopRequest },
    Gold(u32),
    Story(#[serde(with = "wire::order")] Arc<Order>),
    Invite(Uuid),
    Accept(u64),
    Offer(u64, Vec<Uuid>, u64),
    Confirm(u64, u32),
}

/// And whether the client is told what comes of it.
type Asking = (Asked, bool);

fn pack(request: Request) -> Asking {
    let asked = match request.kind {
        Kind::Item { req, op } => Asked::Item { req, op },
        Kind::Shop { req, op } => Asked::Shop { req, op },
        Kind::Gold { amount } => Asked::Gold(amount),
        Kind::Story { order } => Asked::Story(order),
        Kind::Invite { partner } => Asked::Invite(partner),
        Kind::Accept { deal } => Asked::Accept(deal),
        Kind::Offer { deal, items, gold } => Asked::Offer(deal, items, gold),
        Kind::Confirm { deal, version } => Asked::Confirm(deal, version),
    };
    (asked, request.answer)
}

fn unpack((asked, answer): Asking) -> Request {
    let kind = match asked {
        Asked::Item { req, op } => Kind::Item { req, op },
        Asked::Shop { req, op } => Kind::Shop { req, op },
        Asked::Gold(amount) => Kind::Gold { amount },
        Asked::Story(order) => Kind::Story { order },
        Asked::Invite(partner) => Kind::Invite { partner },
        Asked::Accept(deal) => Kind::Accept { deal },
        Asked::Offer(deal, items, gold) => Kind::Offer { deal, items, gold },
        Asked::Confirm(deal, version) => Kind::Confirm { deal, version },
    };
    Request { kind, answer }
}

/// What the keeper has been asked and has not answered. The next core asks the same again.
#[derive(Debug, Serialize, Deserialize)]
struct Unanswered {
    ask: Ask,
    request: Asking,
    used: Option<ItemId>,
    asked: u32,
    by_story: Vec<Recount>,
    others: Vec<Recount>,
}

/// The copy of its belongings, which is as old as it may be: the next core asks the keeper for
/// everything.
#[derive(Debug, Serialize, Deserialize)]
struct Bag {
    items: Vec<ItemState>,
    gold: u64,
    rev: u64,
    running: Option<Unanswered>,
    waiting: Vec<Asking>,
    is_stuck: bool,
}

impl Bag {
    fn of(belongings: Belongings) -> Self {
        let running = belongings.running.map(|running| Unanswered {
            ask: running.ask,
            request: pack(running.request),
            used: running.used,
            asked: running.asked,
            by_story: running.by_story,
            others: running.others,
        });
        let items = belongings.assets.inventory.items();
        Self {
            items: items.map(ItemState::from).collect(),
            gold: belongings.assets.gold,
            rev: belongings.rev,
            running,
            waiting: belongings.waiting.into_iter().map(pack).collect(),
            is_stuck: belongings.is_stuck,
        }
    }

    /// `epoch`: of the core that it comes to.
    fn belongings(self, epoch: i64, tick: u32) -> Option<Belongings> {
        let items = self.items.into_iter().map(Item::from);
        let assets = Assets::of(items, self.gold).ok()?;
        let mut belongings = Belongings::with(assets, self.rev);
        belongings.running = self.running.map(|running| Running {
            ask: Ask {
                epoch,
                ..running.ask
            },
            request: unpack(running.request),
            used: running.used,
            asked: running.asked,
            sent: tick,
            by_story: running.by_story,
            others: running.others,
        });
        belongings.waiting = self.waiting.into_iter().map(unpack).collect();
        belongings.is_stuck = self.is_stuck;
        Some(belongings)
    }
}

/// See the module.
#[derive(Debug, Serialize, Deserialize)]
pub(in crate::sim) struct Traveller {
    pub character: Uuid,
    pub entity: EntityId,
    hop: u32,
    /// The receiver owns it in the database at this epoch.
    pub epoch: i64,
    /// Identifies its last save.
    pub last_save: Option<i64>,
    /// Milliseconds until the next. Whoever crosses borders all the time is saved as well.
    pub save_in: u32,
    pub session: Option<String>,
    /// Milliseconds until it leaves, while its client is gone.
    pub leaves_in: Option<u32>,
    /// The last tick of each area whose events the client was told.
    heard: Vec<u32>,
    name: String,
    position: Vec3,
    yaw: f32,
    hp: u32,
    mana: u32,
    xp: u64,
    bag: Bag,
    deal: Option<DealCopy>,
    ended: Option<Ended>,
    stories: StoryState,
    input: InputQueue,
    fighter: Fighter,
    blasts: Vec<BlastState>,
    logout: Option<u32>,
    places: Vec<(StoryId, NodeId, story::Place)>,
    areas: Vec<AreaId>,
    use_ready: u32,
    offers: Vec<Offer>,
    hints: Hints,
    portal_ready: u32,
    stats_changed: bool,
    view: Vec<EntityId>,
}

/// What the core knows about the character beside the map.
pub(super) struct Papers {
    pub epoch: i64,
    pub last_save: Option<i64>,
    pub save_in: u32,
    pub leaves_in: Option<u32>,
}

/// What a player who arrived has been told where it came from.
#[derive(Debug)]
pub(in crate::sim) struct Heard {
    ticks: Vec<u32>,
    /// It was not told anything here yet.
    pub is_new: bool,
    until: u32,
}

impl Heard {
    pub fn knows(&self, (area, tick): (u8, u32)) -> bool {
        let last = self.ticks.get(usize::from(area));
        last.is_some_and(|last| tick <= *last)
    }

    pub fn is_over(&self, tick: u32) -> bool {
        tick >= self.until
    }
}

impl MapState {
    /// Who has to be handed to another core, and which.
    pub(super) fn strays(&self) -> Vec<(EntityId, Uuid, u8)> {
        let Some(area) = &self.area else {
            return Vec::new();
        };
        let strays = self.players.iter().filter_map(|(id, player)| {
            let to = area.strayed_to(player.character.position)?;
            // Without a client nobody walks. Others have to be known to their gateway here
            // before it is sent on.
            let ready = !player.frozen
                && player.session.as_ref().is_some_and(Session::is_linked)
                && self.tick >= player.stays_until
                && area.is_alive(to);
            ready.then_some((*id, player.character.id, to))
        });
        strays.collect()
    }

    /// Takes a player off this core. A copy of it stays. Returns it and its session.
    pub(super) fn send_off(
        &mut self,
        id: EntityId,
        to: u8,
        papers: Papers,
    ) -> Option<(Traveller, Option<Session>)> {
        // What cannot travel.
        self.end_talk(id, None);
        self.lose_followers(id);

        let vital = self.vital_of(self.player(id)?);
        let area = self.area.as_mut()?;
        // Whoever has the drop tells the next core if there is anything to tell.
        area.wanted.retain(|_, w| w.player != id);
        let heard = (0u8..).zip(&area.neighbours).map(|(index, other)| {
            if index == area.index {
                self.tick
            } else {
                other.tick
            }
        });
        let heard = heard.collect();
        let player = self.players.remove(&id)?;
        // The copy gets an entry of its own.
        self.grid.remove(id, player.character.position);
        let character = player.character;
        let hop = player.hop.saturating_add(1);
        let blasts = self.take_blasts(id);
        let traveller = Traveller {
            character: character.id,
            entity: id,
            hop,
            epoch: papers.epoch,
            last_save: papers.last_save,
            save_in: papers.save_in,
            session: player.session.as_ref().map(|s| s.id.to_string()),
            leaves_in: papers.leaves_in,
            heard,
            xp: character.xp(),
            name: character.name,
            position: character.position,
            yaw: character.yaw,
            hp: character.hp,
            mana: character.mana,
            bag: Bag::of(character.belongings),
            deal: player.deal,
            ended: player.ended,
            stories: character.stories,
            input: player.input,
            fighter: player.fighter,
            blasts,
            logout: player.logout,
            places: player.places,
            areas: player.areas,
            use_ready: player.use_ready,
            offers: player.offers,
            hints: player.hints,
            portal_ready: player.portal_ready,
            stats_changed: player.stats_changed,
            view: player.view,
        };
        let ghost = Ghost {
            area: to,
            hop,
            position: traveller.position,
            yaw: traveller.yaw,
            shape: Shape::Player {
                character: traveller.character,
                name: traveller.name.clone(),
            },
            vital,
            // Should it never arrive.
            confirm_by: Some(self.tick.saturating_add(PATIENCE)),
        };
        self.put_ghost(id, ghost);
        if let Some(area) = &mut self.area {
            area.passed.insert(id, (to, hop));
        }
        Some((traveller, player.session))
    }

    /// The other half of [`send_off`](Self::send_off). False if it makes no sense.
    pub(super) fn take_in(&mut self, traveller: Traveller, session: Option<Session>) -> bool {
        let finite = traveller.position.is_finite() && traveller.yaw.is_finite();
        let belongings = traveller.bag.belongings(traveller.epoch, self.tick);
        let new = finite && !self.owns(traveller.entity);
        let Some(belongings) = belongings.filter(|_| new) else {
            return false;
        };
        let mut character = Character::new(
            traveller.character,
            traveller.name,
            traveller.xp,
            belongings,
            &self.data,
        );
        character.position = traveller.position;
        character.yaw = traveller.yaw;
        character.hp = traveller.hp;
        character.mana = traveller.mana;
        character.stories = traveller.stories;
        self.add_blasts(traveller.entity, traveller.blasts);
        let mut input = traveller.input;
        input.await_missing();
        let id = traveller.entity;
        let (position, yaw) = (character.position, character.yaw);
        let player = Player {
            character,
            session,
            input,
            fighter: traveller.fighter,
            epoch: traveller.epoch,
            deal: traveller.deal,
            ended: traveller.ended,
            frozen: false,
            logout: traveller.logout,
            talk: None,
            places: traveller.places,
            areas: traveller.areas,
            use_ready: traveller.use_ready,
            offers: traveller.offers,
            hints: traveller.hints,
            portal_ready: traveller.portal_ready,
            stats_changed: traveller.stats_changed,
            // The gateway repeats that wish.
            owners: None,
            view: traveller.view,
            hop: traveller.hop,
            crossing: false,
            stays_until: self.tick,
            heard: Some(Heard {
                ticks: traveller.heard,
                is_new: true,
                until: self.tick.saturating_add(REMEMBER),
            }),
        };
        let moved_tick = self.tick;
        let entry = GridEntry {
            id,
            is_player: true,
            position,
            yaw,
            moved_tick,
        };
        // Its copy, if there was one.
        match self.ghosts.remove(&id) {
            Some(ghost) => self.grid.update(ghost.position, entry),
            None => self.grid.insert(entry),
        }
        self.players.insert(id, player);
        true
    }
}
