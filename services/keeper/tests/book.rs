//! The book step by step: what is planned together, what is answered and when,
//! and what becomes of it when it cannot be written.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use keeper_service::book::Book;
use keeper_service::write::{Owner, Stored, Write, WriteError};
use keeping::{
    Act, Ask, Change, EnterError, Exchange, FromKeeper, Progress, Refusal, Stage, Standing,
    ToKeeper, TradeNews,
};
use protocol::{
    ActionError, ItemError, ItemRequest, ShopError, TradeClosed, TradeError, TradeView,
};
use rules::{Item, Place};
use uuid::Uuid;

const EAST: &str = "east";
const WEST: &str = "west";

type Results = Vec<(Uuid, Result<(), Refusal>)>;

/// The book, and a database that holds what characters had at first.
struct Desk {
    book: Book,
    stored: HashMap<Uuid, Stored>,
    now: Instant,
}

impl Desk {
    fn new() -> Self {
        Self {
            book: Book::new(Arc::new(data().clone()), []),
            stored: HashMap::new(),
            now: Instant::now(),
        }
    }

    fn character(&mut self, core: &str, gold: i64, items: Vec<Item>) -> Uuid {
        let id = Uuid::new_v4();
        let stored = Stored {
            name: "Somebody".into(),
            owner: Some(Owner {
                core: core.into(),
                epoch: 1,
            }),
            items,
            gold,
        };
        self.stored.insert(id, stored);
        id
    }

    /// The same, and it has entered.
    fn enters(&mut self, core: &str, gold: i64, items: Vec<Item>) -> Uuid {
        let id = self.character(core, gold, items);
        self.say(core, enter(id, 1));
        let replies = self.settle();
        assert!(
            matches!(
                &replies[..],
                [(_, FromKeeper::Entered { result: Ok(_), .. })]
            ),
            "{replies:?}"
        );
        id
    }

    fn say(&mut self, core: &str, message: ToKeeper) {
        self.book.take(&core.into(), message);
    }

    fn ask(&mut self, core: &str, character: Uuid, act: Act) -> Uuid {
        let ask = ask(character, 1, act);
        let id = ask.id;
        self.say(core, ToKeeper::Ask(ask));
        id
    }

    fn plan(&mut self) -> Vec<Write> {
        self.book.plan(1000, self.now).expect("something to plan")
    }

    fn look_up(&mut self) -> bool {
        let lookups = self.book.lookups();
        let any = !lookups.is_empty();
        for lookup in lookups {
            let stored = self.stored.get(&lookup.character).cloned();
            self.book.looked_up(lookup, Ok(stored));
        }
        any
    }

    /// Everything that is waiting, and it can all be written.
    fn settle(&mut self) -> Vec<(Arc<str>, FromKeeper)> {
        loop {
            while self.book.plan(1000, self.now).is_some() {
                self.book.written(Ok(()));
            }
            if !self.look_up() {
                return self.book.replies();
            }
        }
    }

    fn results(&mut self) -> Results {
        results(&self.settle())
    }

    /// Asks for one thing.
    fn does(&mut self, core: &str, character: Uuid, act: Act) -> Result<(), Refusal> {
        self.ask(core, character, act);
        self.results()[0].1
    }

    fn standing(&mut self, core: &str, character: Uuid) -> Standing {
        self.say(
            core,
            ToKeeper::Enter {
                character,
                epoch: 1,
                fresh: false,
            },
        );
        match self.settle().pop() {
            Some((
                _,
                FromKeeper::Entered {
                    result: Ok(standing),
                    ..
                },
            )) => standing,
            other => panic!("{other:?}"),
        }
    }

    fn items(&mut self, core: &str, character: Uuid) -> Vec<Item> {
        let standing = self.standing(core, character);
        standing.items.into_iter().map(Item::from).collect()
    }
}

fn results(replies: &[(Arc<str>, FromKeeper)]) -> Results {
    let pick = |(_, reply): &(Arc<str>, FromKeeper)| match reply {
        FromKeeper::Answer { id, result, .. } => Some((*id, *result)),
        _ => None,
    };
    replies.iter().filter_map(pick).collect()
}

/// What a core is told of trades.
fn news(replies: &[(Arc<str>, FromKeeper)], to: &str) -> Vec<TradeNews> {
    let pick = |(core, reply): &(Arc<str>, FromKeeper)| match reply {
        FromKeeper::Trade { news, .. } if **core == *to => Some(news.clone()),
        _ => None,
    };
    replies.iter().filter_map(pick).collect()
}

fn thing(key: &str, place: Place, quantity: u16) -> Item {
    Item {
        id: Uuid::new_v4(),
        template: item(key),
        place,
        quantity,
    }
}

fn down() -> WriteError {
    WriteError::Unavailable("down".into())
}

// ------------------------------------------------------------- requests ---

#[test]
fn every_kind_of_request() {
    let mut d = Desk::new();
    let (sword, potions) = (
        thing("iron_sword", Place::Bag(0), 1),
        thing("health_potion", Place::Bag(1), 5),
    );
    let (blade, drink) = (sword.id, potions.id);
    let c = d.enters(EAST, 100, vec![sword, potions]);
    let request = Act::Item;
    let asks = [
        request(ItemRequest::Equip { item: blade }),
        request(ItemRequest::Unequip { item: blade }),
        request(ItemRequest::MoveInBag {
            item: blade,
            to_slot: 9,
        }),
        request(ItemRequest::Use { item: drink }),
        Act::Sell {
            item: drink,
            quantity: 2,
        },
        Act::Buy {
            item: item("health_potion"),
            quantity: 3,
        },
        Act::Earn { gold: 7 },
        Act::Loot { item: item("herb") },
    ];
    for act in asks {
        assert_eq!(d.does(EAST, c, act.clone()), Ok(()), "{act:?}");
    }
    let standing = d.standing(EAST, c);
    // Two potions for a quarter of 10 each, rounded down, and three for 30.
    assert_eq!(standing.gold, 100 + 4 - 30 + 7);
    let found = d.items(EAST, c);
    let mut found: Vec<_> = found.iter().map(|i| (i.template.0, i.quantity)).collect();
    found.sort();
    let expected = [("iron_sword", 1), ("health_potion", 5), ("herb", 1)];
    assert_eq!(found, expected.map(|(key, n)| (item(key).0, n)));
    let destroy = request(ItemRequest::Destroy { item: blade });
    assert_eq!(d.does(EAST, c, destroy), Ok(()));
    assert_eq!(d.items(EAST, c).len(), 2);
}

#[test]
fn what_is_refused_changes_nothing() {
    let mut d = Desk::new();
    let pelts = (0..30).map(|slot| thing("wolf_pelt", Place::Bag(slot), 1));
    let pelts: Vec<_> = pelts.collect();
    let pelt = pelts[0].id;
    let c = d.enters(EAST, 10, pelts);
    let before = d.standing(EAST, c);
    let nobody = Uuid::new_v4();
    let buy = |key: &str, quantity| Act::Buy {
        item: item(key),
        quantity,
    };
    let refused = [
        (
            Act::Item(ItemRequest::Use { item: pelt }),
            Refusal::Item(ItemError::NotUsable),
        ),
        (
            Act::Item(ItemRequest::Equip { item: nobody }),
            Refusal::Item(ItemError::NoSuchItem),
        ),
        (
            Act::Loot {
                item: item("iron_sword"),
            },
            Refusal::Loot(ActionError::BagFull),
        ),
        (
            buy("iron_sword", 1),
            Refusal::Shop(ShopError::NotEnoughGold),
        ),
        (buy("health_potion", 1), Refusal::Shop(ShopError::BagFull)),
        (
            buy("health_potion", 0),
            Refusal::Shop(ShopError::InvalidQuantity),
        ),
        (
            buy("health_potion", 100),
            Refusal::Shop(ShopError::InvalidQuantity),
        ),
        (
            Act::Sell {
                item: nobody,
                quantity: 1,
            },
            Refusal::Shop(ShopError::InvalidItem),
        ),
        (
            Act::Confirm {
                deal: 5,
                version: 1,
            },
            Refusal::Trade(TradeError::WrongState),
        ),
    ];
    for (act, refusal) in refused {
        d.ask(EAST, c, act.clone());
        assert_eq!(d.plan(), [], "{act:?}");
        d.book.written(Ok(()));
        assert_eq!(results(&d.settle())[0].1, Err(refusal), "{act:?}");
    }
    assert_eq!(d.standing(EAST, c), before);
}

/// A reward: things for things, with what the story remembers of it.
#[test]
fn an_exchange_goes_with_its_progress_and_only_with_what_it_was_worked_out_for() {
    let mut d = Desk::new();
    let c = d.enters(EAST, 10, vec![thing("herb", Place::Bag(0), 3)]);
    let rev = d.standing(EAST, c).rev;
    let progress = Progress {
        rev: 4,
        level: 2,
        xp: 50,
        stories: None,
    };
    let exchange = |seen, take| {
        Act::Exchange(Box::new(Exchange {
            seen,
            take: vec![(item("herb"), take)],
            take_gold: 0,
            give: vec![(item("health_potion"), 2)],
            give_gold: 40,
            progress: progress.clone(),
        }))
    };
    assert_eq!(d.does(EAST, c, exchange(rev + 1, 3)), Err(Refusal::Stale));
    assert_eq!(d.does(EAST, c, exchange(rev, 4)), Err(Refusal::Story));
    d.ask(EAST, c, exchange(rev, 3));
    let writes = d.plan();
    assert_eq!(writes[0].progress, Some((c, progress)));
    d.book.written(Ok(()));
    assert_eq!(d.results()[0].1, Ok(()));
    assert_eq!(d.standing(EAST, c).gold, 50);
    let items = d.items(EAST, c);
    assert_eq!((items.len(), items[0].quantity), (1, 2));
}

#[test]
fn many_requests_are_one_transaction_and_a_bad_one_is_left_out() {
    let mut d = Desk::new();
    let characters: Vec<Uuid> = (0..50).map(|_| d.enters(EAST, 0, vec![])).collect();
    let mut ids = Vec::new();
    for (n, c) in characters.iter().enumerate() {
        let act = if n % 10 == 0 {
            Act::Buy {
                item: item("iron_sword"),
                quantity: 1,
            }
        } else {
            Act::Earn { gold: 5 }
        };
        ids.push(d.ask(EAST, *c, act));
    }
    let writes = d.plan();
    assert_eq!(writes.len(), 45);
    assert!(d.book.replies().is_empty(), "nothing before the commit");
    d.book.written(Ok(()));
    let answers = d.results();
    assert_eq!(answers.iter().map(|a| a.0).collect::<Vec<_>>(), ids);
    for (n, (_, result)) in answers.iter().enumerate() {
        let poor = Err(Refusal::Shop(ShopError::NotEnoughGold));
        let expected = if n % 10 == 0 { poor } else { Ok(()) };
        assert_eq!(*result, expected);
    }
    assert_eq!(d.book.counts().transactions, 1);
}

/// The database refuses a batch: the requests go one by one, and only the one
/// that is in the way fails.
#[test]
fn one_that_cannot_be_written_does_not_fail_the_others() {
    let mut d = Desk::new();
    let characters: Vec<Uuid> = (0..5).map(|_| d.enters(EAST, 0, vec![])).collect();
    for c in &characters {
        d.ask(EAST, *c, Act::Earn { gold: 5 });
    }
    let bad = characters[2];
    assert_eq!(d.plan().len(), 5);
    d.book.written(Err(WriteError::Refused("somebody".into())));
    assert!(d.book.replies().is_empty());
    // What comes now has to wait behind them.
    d.ask(EAST, characters[0], Act::Earn { gold: 100 });
    for c in &characters {
        let writes = d.plan();
        assert_eq!((writes.len(), writes[0].owners[0].0), (1, *c));
        d.book.written(if *c == bad {
            Err(WriteError::Refused("this one".into()))
        } else {
            Ok(())
        });
    }
    let answers = d.results();
    let failed: Vec<bool> = answers.iter().map(|a| a.1.is_err()).collect();
    assert_eq!(failed, [false, false, true, false, false, false]);
    assert_eq!(d.standing(EAST, characters[0]).gold, 105);
    // It was in doubt, so it is read again.
    assert_eq!(d.standing(EAST, bad).gold, 0);
}

#[test]
fn a_repeated_request_gets_the_first_answer_and_does_nothing() {
    let mut d = Desk::new();
    let c = d.enters(EAST, 100, vec![]);
    let earn = ask(c, 1, Act::Earn { gold: 5 });
    let buy = ask(
        c,
        1,
        Act::Buy {
            item: item("iron_sword"),
            quantity: 2,
        },
    );
    // Also twice in one batch.
    for _ in 0..2 {
        d.say(EAST, ToKeeper::Ask(earn.clone()));
        d.say(EAST, ToKeeper::Ask(buy.clone()));
    }
    let poor = Err(Refusal::Shop(ShopError::NotEnoughGold));
    let answers: Vec<_> = d.results().into_iter().map(|a| a.1).collect();
    assert_eq!(answers, [Ok(()), poor, Ok(()), poor]);
    // It could pay now, but that was another request.
    assert_eq!(d.does(EAST, c, Act::Earn { gold: 500 }), Ok(()));
    d.say(EAST, ToKeeper::Ask(earn));
    d.say(EAST, ToKeeper::Ask(buy));
    let answers: Vec<_> = d.results().into_iter().map(|a| a.1).collect();
    assert_eq!(answers, [Ok(()), poor]);
    assert_eq!(d.standing(EAST, c).gold, 605);
    assert_eq!(d.book.counts().repeated, 4);
}

/// The player was told that it failed. If it was not done, it never is.
#[test]
fn a_withdrawn_request_is_done_only_if_it_was_before() {
    let mut d = Desk::new();
    let c = d.enters(EAST, 100, vec![]);
    let buy = |id| Ask {
        id,
        withdrawn: false,
        ..ask(
            c,
            1,
            Act::Buy {
                item: item("herb"),
                quantity: 1,
            },
        )
    };
    let withdrawn = |id| Ask {
        withdrawn: true,
        ..buy(id)
    };
    let (done, not_done) = (Uuid::new_v4(), Uuid::new_v4());
    let asks = [
        (buy(done), Ok(())),
        (withdrawn(done), Ok(())),
        (withdrawn(not_done), Err(Refusal::Failed)),
        (buy(not_done), Err(Refusal::Failed)),
    ];
    for (ask, expected) in asks {
        d.say(EAST, ToKeeper::Ask(ask));
        assert_eq!(d.results()[0].1, expected);
    }
    assert_eq!(d.standing(EAST, c).gold, 99);
}

#[test]
fn a_full_bag_is_no_last_word_about_a_drop() {
    let mut d = Desk::new();
    let pelts = (0..30).map(|slot| thing("wolf_pelt", Place::Bag(slot), 1));
    let pelts: Vec<_> = pelts.collect();
    let pelt = pelts[3].id;
    let c = d.enters(EAST, 0, pelts);
    // The core of the drop is not that of the character.
    let drop = ask(
        c,
        0,
        Act::Loot {
            item: item("iron_sword"),
        },
    );
    d.say(WEST, ToKeeper::Ask(drop.clone()));
    let full = Err(Refusal::Loot(ActionError::BagFull));
    assert_eq!(d.results()[0].1, full);
    let destroy = Act::Item(ItemRequest::Destroy { item: pelt });
    assert_eq!(d.does(EAST, c, destroy), Ok(()));
    for _ in 0..2 {
        d.say(WEST, ToKeeper::Ask(drop.clone()));
        let replies = d.settle();
        let (to, answer) = replies.last().unwrap();
        assert_eq!(&**to, WEST);
        assert!(matches!(
            answer,
            FromKeeper::Answer {
                result: Ok(()),
                change: None,
                ..
            }
        ));
    }
    let items = d.items(EAST, c);
    let swords = items.iter().filter(|i| i.template == item("iron_sword"));
    assert_eq!(swords.map(|i| i.id).collect::<Vec<_>>(), [drop.id]);
}

/// Whoever owns the character hears of loot from elsewhere.
#[test]
fn loot_from_another_core_is_told_to_the_owner() {
    let mut d = Desk::new();
    let c = d.enters(EAST, 0, vec![]);
    let rev = d.standing(EAST, c).rev;
    let herb = Act::Loot { item: item("herb") };
    d.say(WEST, ToKeeper::Ask(ask(c, 0, herb)));
    let replies = d.settle();
    let [(east, FromKeeper::Changed { character, change }), (west, FromKeeper::Answer { .. })] =
        &replies[..]
    else {
        panic!("{replies:?}")
    };
    assert_eq!((&**east, &**west, *character), (EAST, WEST, c));
    let Change {
        rev: next, upserts, ..
    } = change;
    assert_eq!((*next, upserts.len()), (rev + 1, 1));
}

// --------------------------------------------------------------- owners ---

#[test]
fn an_outdated_owner_is_rejected() {
    let mut d = Desk::new();
    let c = d.enters(EAST, 0, vec![]);
    let earn = |epoch| ToKeeper::Ask(ask(c, epoch, Act::Earn { gold: 5 }));
    // The other core at the right epoch, and this one at an older.
    d.say(WEST, earn(1));
    d.say(EAST, earn(0));
    let rejected: Vec<_> = d.results().into_iter().map(|a| a.1).collect();
    assert_eq!(rejected, [Err(Refusal::NotOwner); 2]);
    // Somebody says that it is a later owner, but the database does not know it.
    d.say(WEST, earn(2));
    assert_eq!(d.results()[0].1, Err(Refusal::NotOwner));
    assert_eq!(d.does(EAST, c, Act::Earn { gold: 1 }), Ok(()));
    // Now it is.
    d.stored.get_mut(&c).unwrap().owner = Some(Owner {
        core: WEST.into(),
        epoch: 2,
    });
    d.say(WEST, earn(2));
    assert_eq!(d.results()[0].1, Ok(()));
    d.say(EAST, earn(1));
    assert_eq!(d.results()[0].1, Err(Refusal::NotOwner));
    d.say(EAST, enter(c, 1));
    let replies = d.settle();
    let refused = |r: &FromKeeper| {
        matches!(
            r,
            FromKeeper::Entered {
                result: Err(EnterError::NotOwner),
                ..
            }
        )
    };
    assert!(refused(&replies[0].1), "{replies:?}");
}

/// Requests keep their order, also those that come while the character is still
/// being read.
#[test]
fn requests_of_a_character_are_done_in_order() {
    let mut d = Desk::new();
    let sword = thing("iron_sword", Place::Bag(0), 1);
    let blade = sword.id;
    let c = d.character(EAST, 0, vec![sword]);
    let mut ids = Vec::new();
    let to = |to_slot| {
        Act::Item(ItemRequest::MoveInBag {
            item: blade,
            to_slot,
        })
    };
    d.say(EAST, enter(c, 1));
    for slot in 1..5 {
        ids.push(d.ask(EAST, c, to(slot)));
    }
    // Asked for, but the answer is not here yet.
    assert!(d.book.plan(1000, d.now).is_none());
    let lookups = d.book.lookups();
    assert_eq!(lookups.len(), 1);
    for slot in 5..9 {
        ids.push(d.ask(EAST, c, to(slot)));
    }
    assert!(d.book.plan(1000, d.now).is_none());
    let stored = d.stored.get(&c).cloned();
    d.book.looked_up(lookups[0], Ok(stored));
    let answers = d.results();
    assert!(answers.iter().all(|(_, result)| result.is_ok()));
    assert_eq!(answers.into_iter().map(|a| a.0).collect::<Vec<_>>(), ids);
    assert_eq!(d.items(EAST, c)[0].place, Place::Bag(8));
}

#[test]
fn without_a_database_requests_fail_and_later_they_do_not() {
    let mut d = Desk::new();
    let c = d.enters(EAST, 100, vec![]);
    let earn = ask(c, 1, Act::Earn { gold: 5 });
    d.say(EAST, ToKeeper::Ask(earn.clone()));
    let herb = Act::Buy {
        item: item("herb"),
        quantity: 1,
    };
    let buy = ask(c, 1, herb);
    d.say(EAST, ToKeeper::Ask(buy.clone()));
    assert_eq!(d.plan().len(), 2);
    d.book.written(Err(down()));
    let answers: Vec<_> = d.results().into_iter().map(|a| a.1).collect();
    assert_eq!(answers, [Err(Refusal::Failed); 2]);
    assert_eq!(d.standing(EAST, c).gold, 100);
    // What was earned is asked for until it works. A player who was told that
    // nothing was bought does not get it later.
    d.say(EAST, ToKeeper::Ask(earn));
    d.say(EAST, ToKeeper::Ask(buy));
    let answers: Vec<_> = d.results().into_iter().map(|a| a.1).collect();
    assert_eq!(answers, [Ok(()), Err(Refusal::Failed)]);
    assert_eq!(d.standing(EAST, c).gold, 105);

    // Nobody can be read either.
    let other = d.character(EAST, 0, vec![]);
    d.say(EAST, enter(other, 1));
    assert!(d.book.plan(1000, d.now).is_none());
    let lookup = d.book.lookups()[0];
    d.book.looked_up(lookup, Err("down".into()));
    let replies = d.settle();
    assert!(matches!(
        replies[0].1,
        FromKeeper::Entered {
            result: Err(EnterError::Unavailable),
            ..
        }
    ));
}

#[test]
fn whoever_leaves_is_forgotten_and_read_again() {
    let mut d = Desk::new();
    let c = d.enters(EAST, 100, vec![]);
    d.say(
        EAST,
        ToKeeper::Leave {
            character: c,
            epoch: 0,
        },
    );
    d.settle();
    assert_eq!(d.book.character_count(), 1, "that was somebody from before");
    d.say(
        EAST,
        ToKeeper::Leave {
            character: c,
            epoch: 1,
        },
    );
    d.settle();
    assert_eq!(d.book.character_count(), 0);
    d.stored.get_mut(&c).unwrap().gold = 70;
    assert_eq!(d.standing(EAST, c).gold, 70);
}

// --------------------------------------------------------------- trades ---

struct Trading {
    d: Desk,
    a: Uuid,
    b: Uuid,
    sword: Uuid,
    deal: u64,
}

impl Trading {
    /// Two players on different cores, one with 100 gold and one with a sword.
    fn new() -> Self {
        let mut d = Desk::new();
        let a = d.enters(EAST, 100, vec![]);
        let sword = thing("iron_sword", Place::Bag(0), 1);
        let blade = sword.id;
        let b = d.enters(WEST, 0, vec![sword]);
        let mut t = Self {
            d,
            a,
            b,
            sword: blade,
            deal: 0,
        };
        t.open();
        t
    }

    fn open(&mut self) {
        let partner = self.b;
        self.d.ask(EAST, self.a, Act::Invite { partner });
        let told = self.d.settle();
        let [TradeNews::Is(deal)] = &news(&told, WEST)[..] else {
            panic!("{told:?}")
        };
        assert_eq!((deal.partner, &deal.stage), (self.a, &Stage::Invited));
        self.deal = deal.id;
        let deal = self.deal;
        assert_eq!(self.d.does(WEST, self.b, Act::Accept { deal }), Ok(()));
    }

    /// What this one sees afterwards.
    fn act(&mut self, core: &str, act: Act) -> TradeView {
        let who = if core == EAST { self.a } else { self.b };
        let id = self.d.ask(core, who, act);
        let replies = self.d.settle();
        assert!(results(&replies).contains(&(id, Ok(()))), "{replies:?}");
        match news(&replies, core).pop() {
            Some(TradeNews::Is(keeping::Deal {
                stage: Stage::Open(view),
                ..
            })) => view,
            other => panic!("{other:?}"),
        }
    }

    fn offer(&mut self, core: &str, items: Vec<Uuid>, gold: u64) -> TradeView {
        let deal = self.deal;
        self.act(core, Act::Offer { deal, items, gold })
    }

    fn confirm(&self, version: u32) -> Act {
        let deal = self.deal;
        Act::Confirm { deal, version }
    }

    /// Up to the second confirmation.
    fn agree(&mut self) -> Act {
        self.offer(EAST, vec![], 60);
        let version = self.offer(WEST, vec![self.sword], 0).version;
        let confirm = self.confirm(version);
        assert!(self.act(EAST, confirm.clone()).my_confirmed);
        confirm
    }

    fn owns_sword(&mut self) -> [bool; 2] {
        let sword = self.sword;
        [(EAST, self.a), (WEST, self.b)]
            .map(|(core, who)| self.d.items(core, who).iter().any(|i| i.id == sword))
    }
}

fn closed(reason: TradeClosed) -> impl Fn(&TradeNews) -> bool {
    move |news| matches!(news, TradeNews::Closed { reason: Some(r), .. } if *r == reason)
}

#[test]
fn a_trade_between_two_cores_is_one_write() {
    let mut t = Trading::new();
    let confirm = t.agree();
    t.d.ask(WEST, t.b, confirm);
    let writes = t.d.plan();
    let [write] = &writes[..] else {
        panic!("{writes:?}")
    };
    assert_eq!((write.items.len(), write.gold.len()), (1, 2));
    assert_eq!(write.owners.len(), 2);
    assert!(t.d.book.replies().is_empty());
    t.d.book.written(Ok(()));
    let replies = t.d.settle();
    for core in [EAST, WEST] {
        let last = news(&replies, core).pop().unwrap();
        assert!(closed(TradeClosed::Completed)(&last), "{last:?}");
    }
    assert_eq!(t.owns_sword(), [true, false]);
    let (a, b) = (t.a, t.b);
    assert_eq!(t.d.standing(EAST, a).gold, 40);
    assert_eq!(t.d.standing(WEST, b).gold, 60);
    assert_eq!(t.d.book.trade_count(), 0);
}

#[test]
fn another_offer_clears_both_confirmations() {
    let mut t = Trading::new();
    let confirm = t.agree();
    let view = t.offer(WEST, vec![], 0);
    assert!(!view.my_confirmed && !view.their_confirmed);
    // Seen before the change.
    assert_eq!(
        t.d.does(WEST, t.b, confirm),
        Err(Refusal::Trade(TradeError::StaleVersion))
    );
    assert_eq!(t.owns_sword(), [false, true]);
}

#[test]
fn a_trade_that_is_not_written_is_over_and_nothing_has_changed() {
    let mut t = Trading::new();
    let confirm = t.agree();
    t.d.ask(WEST, t.b, confirm.clone());
    assert_eq!(t.d.plan().len(), 1);
    t.d.book.written(Err(down()));
    let replies = t.d.settle();
    for core in [EAST, WEST] {
        let last = news(&replies, core).pop().unwrap();
        assert!(closed(TradeClosed::Failed)(&last), "{last:?}");
    }
    assert_eq!(t.owns_sword(), [false, true]);
    t.open();
    let old = Err(Refusal::Trade(TradeError::WrongState));
    assert_eq!(t.d.does(WEST, t.b, confirm), old, "that was another trade");
}

/// Whatever is offered cannot be used for something else meanwhile.
#[test]
fn what_is_offered_is_locked_until_the_trade_is_over() {
    let mut t = Trading::new();
    t.offer(EAST, vec![], 60);
    t.offer(WEST, vec![t.sword], 0);
    let destroy = Act::Item(ItemRequest::Destroy { item: t.sword });
    let busy = Err(Refusal::Item(ItemError::Busy));
    assert_eq!(t.d.does(WEST, t.b, destroy.clone()), busy);
    let buy = Act::Buy {
        item: item("health_potion"),
        quantity: 5,
    };
    let busy = Err(Refusal::Shop(ShopError::Busy));
    assert_eq!(t.d.does(EAST, t.a, buy.clone()), busy);
    t.d.say(
        EAST,
        ToKeeper::End {
            character: t.a,
            epoch: 1,
            deal: t.deal,
            own: Some(TradeClosed::Cancelled),
            others: TradeClosed::PartnerLeft,
        },
    );
    let replies = t.d.settle();
    assert!(closed(TradeClosed::Cancelled)(&news(&replies, EAST)[0]));
    assert!(closed(TradeClosed::PartnerLeft)(&news(&replies, WEST)[0]));
    assert_eq!(t.d.does(EAST, t.a, buy), Ok(()));
    assert_eq!(t.d.does(WEST, t.b, destroy), Ok(()));
}

#[test]
fn a_trade_ends_with_a_core_and_with_time() {
    let left = closed(TradeClosed::PartnerLeft);
    type End = fn(&mut Trading);
    let ends: [End; 4] = [
        // It has started again, and has nobody.
        |t| t.d.say(EAST, ToKeeper::Present(vec![])),
        |t| t.d.book.lost(&EAST.into()),
        |t| {
            let (character, epoch) = (t.a, 1);
            t.d.say(EAST, ToKeeper::Leave { character, epoch });
        },
        // From another map, or with another client.
        |t| t.d.say(EAST, enter(t.a, 1)),
    ];
    for end in ends {
        let mut t = Trading::new();
        t.agree();
        end(&mut t);
        let replies = t.d.settle();
        assert!(left(&news(&replies, WEST)[0]), "{replies:?}");
        assert_eq!(t.owns_sword(), [false, true]);
    }

    // The line was cut for a moment, and everybody is still there.
    let mut t = Trading::new();
    let confirm = t.agree();
    let present = vec![(t.a, 1)];
    t.d.say(EAST, ToKeeper::Present(present));
    let a = t.a;
    assert!(t.d.standing(EAST, a).deal.is_some());
    // The character goes to another area, and the trade with it.
    t.d.stored.get_mut(&a).unwrap().owner = Some(Owner {
        core: "north".into(),
        epoch: 2,
    });
    t.d.say(
        "north",
        ToKeeper::Enter {
            character: a,
            epoch: 2,
            fresh: false,
        },
    );
    t.d.settle();
    t.d.ask(WEST, t.b, confirm);
    let replies = t.d.settle();
    let last = news(&replies, "north").pop().unwrap();
    assert!(closed(TradeClosed::Completed)(&last), "{last:?}");

    // An invitation that nobody answers.
    let mut t = Trading::new();
    let c = t.d.enters(EAST, 0, vec![]);
    let e = t.d.enters(WEST, 0, vec![]);
    t.d.ask(EAST, c, Act::Invite { partner: e });
    t.d.settle();
    t.d.now += Duration::from_secs(29);
    t.d.book.sweep(t.d.now);
    assert!(t.d.settle().is_empty());
    t.d.now += Duration::from_secs(1);
    t.d.book.sweep(t.d.now);
    let replies = t.d.settle();
    assert!(closed(TradeClosed::Expired)(&news(&replies, WEST)[0]));
    assert_eq!(t.d.book.trade_count(), 1, "the open one goes on");
}
