//! What players of one core do with their belongings, as the keeper is asked for
//! it: mostly loot and gold, sometimes something of their own.

use std::collections::HashMap;
use std::time::Instant;

use keeping::{Act, Ask, Change, FromKeeper, Stage, ToKeeper, TradeNews};
use protocol::{ItemId, ItemRequest, TradeClosed};
use rules::Item;
use uuid::Uuid;

/// Whoever has so many different things in the bag sells before it loots more.
const FULL: usize = 20;

pub struct Goods {
    /// What monsters leave behind.
    pub loot: Vec<ItemId>,
    pub potion: ItemId,
}

#[derive(Default)]
struct Player {
    id: Uuid,
    items: HashMap<Uuid, Item>,
    is_waiting: bool,
    /// The trade: its number and version, and the other one.
    deal: Option<(u64, u32)>,
}

/// What the two of a trade do next.
#[derive(Clone, Copy)]
enum Step {
    Accept,
    Offer,
    Confirm,
    ConfirmToo,
    Over,
}

struct Sent {
    player: usize,
    at: Instant,
    /// Of a trade: what comes next, and with whom.
    then: Option<(Step, usize)>,
}

#[derive(Default)]
pub struct Tally {
    /// From the moment a request is sent until its answer is here.
    pub times: Vec<u32>,
    pub refused: u64,
    pub failed: u64,
    pub trades: u64,
}

pub struct Players {
    players: Vec<Player>,
    by_id: HashMap<Uuid, usize>,
    sent: HashMap<Uuid, Sent>,
    next: usize,
    pub tally: Tally,
}

impl Players {
    pub fn new(ids: &[Uuid]) -> Self {
        let players = ids.iter().map(|id| Player {
            id: *id,
            ..Player::default()
        });
        Self {
            players: players.collect(),
            by_id: ids.iter().enumerate().map(|(n, id)| (*id, n)).collect(),
            sent: HashMap::new(),
            next: 0,
            tally: Tally::default(),
        }
    }

    pub fn waiting(&self) -> usize {
        self.sent.len()
    }

    fn ask(&mut self, player: usize, act: Act, then: Option<(Step, usize)>) -> ToKeeper {
        let id = Uuid::new_v4();
        self.players[player].is_waiting = true;
        let at = Instant::now();
        self.sent.insert(id, Sent { player, at, then });
        ToKeeper::Ask(Ask {
            id,
            character: self.players[player].id,
            epoch: 1,
            act,
            withdrawn: false,
        })
    }

    fn next_idle(&mut self) -> Option<usize> {
        for _ in 0..self.players.len() {
            self.next = (self.next + 1) % self.players.len();
            if !self.players[self.next].is_waiting {
                return Some(self.next);
            }
        }
        None
    }

    /// The next request, of somebody who is not waiting for an answer. None: all are.
    pub fn request(&mut self, goods: &Goods) -> Option<ToKeeper> {
        let n = self.next_idle()?;
        let count = self.players[n].items.len();
        let any = self.players[n].items.values();
        let any = any.min_by_key(|_| fastrand::u32(..)).cloned();
        let sell = |item: Item| Act::Sell {
            item: item.id,
            quantity: item.quantity,
        };
        let earn = Act::Earn {
            gold: fastrand::u32(3..20),
        };
        let act = match (fastrand::u32(0..100), any) {
            (0..45, _) => earn,
            (45..80, Some(item)) if count >= FULL => sell(item),
            (45..80, _) => Act::Loot {
                item: goods.loot[fastrand::usize(..goods.loot.len())],
            },
            (80..88, Some(item)) => Act::Item(ItemRequest::MoveInBag {
                item: item.id,
                to_slot: fastrand::u16(..30),
            }),
            (88..94, _) if count < FULL => Act::Buy {
                item: goods.potion,
                quantity: 1,
            },
            (94..98, Some(item)) => sell(item),
            (98.., _) => {
                if let Some(other) = self.next_idle().filter(|other| *other != n) {
                    let partner = self.players[other].id;
                    self.players[other].is_waiting = true;
                    let then = Some((Step::Accept, other));
                    return Some(self.ask(n, Act::Invite { partner }, then));
                }
                earn
            }
            _ => earn,
        };
        Some(self.ask(n, act, None))
    }

    /// Returns what is asked at once: the next step of a trade.
    pub fn heard(&mut self, replies: Vec<FromKeeper>) -> Vec<ToKeeper> {
        let mut answered = Vec::new();
        for reply in replies {
            match reply {
                FromKeeper::Answer {
                    id, result, change, ..
                } => {
                    let Some(sent) = self.sent.remove(&id) else {
                        continue;
                    };
                    let time = sent.at.elapsed().as_micros();
                    self.tally.times.push(time.try_into().unwrap_or(u32::MAX));
                    match result {
                        Ok(()) => {}
                        Err(keeping::Refusal::Failed) => self.tally.failed += 1,
                        Err(_) => self.tally.refused += 1,
                    }
                    if let Some(change) = change {
                        self.changed(sent.player, change);
                    }
                    answered.push((sent, result.is_ok()));
                }
                FromKeeper::Changed { character, change } => {
                    if let Some(player) = self.by_id.get(&character) {
                        self.changed(*player, change);
                    }
                }
                FromKeeper::Trade { character, news } => {
                    let Some(player) = self.by_id.get(&character) else {
                        continue;
                    };
                    self.players[*player].deal = match news {
                        TradeNews::Is(deal) => {
                            let version = match deal.stage {
                                Stage::Open(view) => view.version,
                                _ => 0,
                            };
                            Some((deal.id, version))
                        }
                        TradeNews::Closed { .. } => None,
                    };
                }
                FromKeeper::Entered { .. } => {}
            }
        }
        let mut next = Vec::new();
        for (sent, worked) in answered {
            next.extend(self.go_on(&sent, worked));
        }
        next
    }

    fn changed(&mut self, player: usize, change: Change) {
        let items = &mut self.players[player].items;
        for id in change.removed {
            items.remove(&id);
        }
        let upserts = change.upserts.into_iter().map(Item::from);
        items.extend(upserts.map(|item| (item.id, item)));
    }

    fn go_on(&mut self, sent: &Sent, worked: bool) -> Option<ToKeeper> {
        let one = sent.player;
        self.players[one].is_waiting = false;
        let (step, other) = sent.then?;
        let deal = self.players[other].deal;
        let (Some((deal, version)), true) = (deal, worked) else {
            self.players[other].is_waiting = false;
            self.tally.trades += u64::from(worked && matches!(step, Step::Over));
            // Refused in the middle: nobody goes on with it.
            let (deal, _) = self.players[one].deal.filter(|_| !worked)?;
            return Some(ToKeeper::End {
                character: self.players[one].id,
                epoch: 1,
                deal,
                own: None,
                others: TradeClosed::Cancelled,
            });
        };
        // They take turns; whoever is not asking is not idle either.
        self.players[one].is_waiting = true;
        let (act, then) = match step {
            Step::Accept => (Act::Accept { deal }, Step::Offer),
            Step::Offer => {
                let items = self.players[other].items.keys().take(1).copied();
                let items = items.collect();
                (
                    Act::Offer {
                        deal,
                        items,
                        gold: 1,
                    },
                    Step::Confirm,
                )
            }
            Step::Confirm => (Act::Confirm { deal, version }, Step::ConfirmToo),
            Step::ConfirmToo => (Act::Confirm { deal, version }, Step::Over),
            Step::Over => {
                self.players[one].is_waiting = false;
                self.players[other].is_waiting = false;
                return None;
            }
        };
        Some(self.ask(other, act, Some((then, one))))
    }
}
