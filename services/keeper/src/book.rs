//! The book of the keeper: what every character in the game has, and what
//! becomes of requests. Plain code without a clock, a database or a network, so
//! that it can be tested step by step.
//!
//! ```text
//!  take ─▶ ready ─plan─▶ a batch ─▶ (the caller writes it) ─▶ written ─▶ replies
//!            ▲  └─ who is that? ─▶ lookups ─▶ (the caller reads) ─▶ looked_up ─┐
//!            └──────────────────────────────────────────────────────────────────┘
//! ```
//!
//! Requests are planned in the order of their arrival on a *draft*. What is in
//! memory changes only once the draft is written, and only then does anybody hear
//! of it. So memory never has what the database has not. If a batch cannot be
//! written, its draft is thrown away and its requests are planned again one by
//! one, which finds the one that was in the way.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gamedata::GameData;
use keeping::{
    template_rules, Act, Change, EnterError, FromKeeper, ItemState, Refusal, Standing, ToKeeper,
    TradeNews, LAYOUT, MAX_GOLD,
};
use protocol::TradeClosed;
use rules::Inventory;
use uuid::Uuid;

use crate::deals::Deal;
use crate::write::{Owner, Stored, Write, WriteError};

/// How long the outcome of a request is remembered, at least. Cores repeat
/// requests for some seconds.
const REMEMBER: Duration = Duration::from_secs(300);

/// Where a message comes from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Origin {
    Core(Arc<str>),
    /// The keeper itself.
    Own(Own),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Own {
    /// A deal is over: not answered in time, or not possible to write.
    Over(u64, TradeClosed),
    /// This core has been gone for too long.
    Lost(Arc<str>),
}

#[derive(Debug, Clone)]
struct Said {
    from: Origin,
    message: Option<ToKeeper>,
    /// The owner of the character has just been read for it.
    looked: bool,
}

/// What a character has, in memory.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    pub name: String,
    pub owner: Option<Owner>,
    /// What it offers in a trade is locked.
    pub inventory: Inventory,
    pub gold: u64,
    pub rev: u64,
    pub deal: Option<u64>,
    pub closed: Option<(u64, Option<TradeClosed>)>,
}

/// To be read from the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Lookup {
    pub character: Uuid,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub requests: u64,
    pub repeated: u64,
    pub refused: u64,
    pub transactions: u64,
    pub written: u64,
    pub fallbacks: u64,
}

/// Outcomes of requests: those of the last `REMEMBER`, and some older.
struct Answers {
    new: HashMap<Uuid, Result<(), Refusal>>,
    old: HashMap<Uuid, Result<(), Refusal>>,
    since: Option<Instant>,
}

impl Answers {
    fn get(&self, id: Uuid) -> Option<Result<(), Refusal>> {
        self.new.get(&id).or_else(|| self.old.get(&id)).copied()
    }

    fn age(&mut self, now: Instant) {
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) >= REMEMBER {
            self.old = std::mem::take(&mut self.new);
            self.since = Some(now);
        }
    }
}

/// Changes to the book that are not written yet, on top of it.
pub(crate) struct Draft<'a> {
    pub data: &'a GameData,
    characters: &'a HashMap<Uuid, Held>,
    deals: &'a HashMap<u64, Deal>,
    answers: &'a Answers,
    pub now: Instant,
    pub made: Made,
}

/// The changes of a [`Draft`], and everything that is said once they are
/// written.
#[derive(Default)]
pub(crate) struct Made {
    /// None: not in memory any more.
    characters: HashMap<Uuid, Option<Held>>,
    /// None: over.
    deals: HashMap<u64, Option<Deal>>,
    answers: HashMap<Uuid, Result<(), Refusal>>,
    pub replies: Vec<(Arc<str>, FromKeeper)>,
    pub last_deal: u64,
    pub last_version: u32,
    /// Trades that are completed by this.
    pub swaps: Vec<u64>,
    counts: Counts,
}

/// Planned and waiting to be written.
struct Pending {
    said: Vec<(Said, bool)>,
    made: Made,
}

pub struct Book {
    data: Arc<GameData>,
    characters: HashMap<Uuid, Held>,
    deals: HashMap<u64, Deal>,
    answers: Answers,
    ready: VecDeque<Said>,
    /// From a batch that was not written: to be planned one by one, before all
    /// others.
    singly: VecDeque<Said>,
    /// Waiting for a lookup, by character.
    parked: HashMap<Uuid, VecDeque<Said>>,
    lookups: Vec<Lookup>,
    pending: Option<Pending>,
    replies: Vec<(Arc<str>, FromKeeper)>,
    last_deal: u64,
    last_version: u32,
    last_rev: u64,
    counts: Counts,
}

/// Rises for ever, also over a restart.
fn micros() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
}

/// Whether the same request gets this answer whenever it is repeated. If a core
/// goes on asking until something works, or may ask for the same later (a drop
/// that did not fit into the bag), a refusal is not the last word.
fn is_final(act: &Act, result: Result<(), Refusal>) -> bool {
    match (result, act) {
        (Ok(()), _) => true,
        (Err(Refusal::Stale | Refusal::NotOwner), _) | (_, Act::Loot { .. }) => false,
        (Err(Refusal::Failed), Act::Earn { .. } | Act::Exchange(_)) => false,
        _ => true,
    }
}

fn owned_by(owner: Option<&Owner>, core: &str, epoch: i64) -> bool {
    owner.is_some_and(|o| *o.core == *core && o.epoch == epoch)
}

impl Book {
    /// `done`: requests that were written lately, before the start.
    pub fn new(data: Arc<GameData>, done: impl IntoIterator<Item = Uuid>) -> Self {
        let started = micros();
        Self {
            data,
            characters: HashMap::new(),
            deals: HashMap::new(),
            answers: Answers {
                new: done.into_iter().map(|id| (id, Ok(()))).collect(),
                old: HashMap::new(),
                since: None,
            },
            ready: VecDeque::new(),
            singly: VecDeque::new(),
            parked: HashMap::new(),
            lookups: Vec::new(),
            pending: None,
            replies: Vec::new(),
            last_deal: started,
            // A version of a trade from before a restart must not fit one after
            // it: this rises by 60 a second, which no trade does for long.
            last_version: (started / 16_384 % (1 << 31)) as u32,
            last_rev: started,
            counts: Counts::default(),
        }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn character_count(&self) -> usize {
        self.characters.len()
    }

    pub fn trade_count(&self) -> usize {
        self.deals.len()
    }

    /// A message has arrived.
    pub fn take(&mut self, core: &Arc<str>, message: ToKeeper) {
        self.ready.push_back(Said {
            from: Origin::Core(core.clone()),
            message: Some(message),
            looked: false,
        });
    }

    fn own(&mut self, what: Own) {
        self.ready.push_back(Said {
            from: Origin::Own(what),
            message: None,
            looked: false,
        });
    }

    /// The line to a core was cut some time ago and it has not come back.
    pub fn lost(&mut self, core: &Arc<str>) {
        self.own(Own::Lost(core.clone()));
    }

    /// Ends invitations that nobody has answered, and forgets old outcomes. To be
    /// called now and then.
    pub fn sweep(&mut self, now: Instant) {
        self.answers.age(now);
        // Read for something that came too late.
        self.characters.retain(|_, held| held.owner.is_some());
        let late = self.deals.iter().filter(|(_, deal)| deal.is_late(now));
        let late: Vec<u64> = late.map(|(id, _)| *id).collect();
        for deal in late {
            self.own(Own::Over(deal, TradeClosed::Expired));
        }
    }

    /// Whether there is something to plan.
    pub fn is_waiting(&self) -> bool {
        self.waiting() > 0
    }

    /// How many messages wait to be planned.
    pub fn waiting(&self) -> usize {
        self.ready.len() + self.singly.len()
    }

    /// What has to be read before some requests can go on. Each is to be answered
    /// with [`looked_up`](Self::looked_up).
    pub fn lookups(&mut self) -> Vec<Lookup> {
        std::mem::take(&mut self.lookups)
    }

    /// What can be said now, in order.
    pub fn replies(&mut self) -> Vec<(Arc<str>, FromKeeper)> {
        std::mem::take(&mut self.replies)
    }

    /// Plans waiting requests, at most so many, and returns what they write, which
    /// may be nothing. None: nothing is waiting. The outcome has to be told with
    /// [`written`](Self::written) before anything else is planned.
    pub fn plan(&mut self, most: usize, now: Instant) -> Option<Vec<Write>> {
        debug_assert!(self.pending.is_none(), "the last batch is still open");
        let mut said = Vec::new();
        let mut writes = Vec::new();
        let made = Made {
            last_deal: self.last_deal,
            last_version: self.last_version,
            ..Made::default()
        };
        let mut draft = Draft {
            data: &self.data,
            characters: &self.characters,
            deals: &self.deals,
            answers: &self.answers,
            now,
            made,
        };
        let (queue, most) = if self.singly.is_empty() {
            (&mut self.ready, most.max(1))
        } else {
            (&mut self.singly, 1)
        };
        while said.len() < most {
            let Some(next) = queue.pop_front() else { break };
            if let Some(character) = draft.unknown(&next, &self.parked) {
                let parked = self.parked.entry(character).or_default();
                if parked.is_empty() {
                    self.lookups.push(Lookup { character });
                }
                parked.push_back(next);
                continue;
            }
            let write = draft.carry_out(&next);
            said.push((next, write.is_some()));
            writes.extend(write);
        }
        if said.is_empty() {
            return None;
        }
        self.pending = Some(Pending {
            said,
            made: draft.made,
        });
        Some(writes)
    }

    /// What has become of the batch that was planned last.
    pub fn written(&mut self, result: Result<(), WriteError>) {
        let Some(Pending { said, made }) = self.pending.take() else {
            return;
        };
        let writes = said.iter().filter(|(_, writes)| *writes).count();
        match result {
            Ok(()) => {
                self.counts.written += writes as u64;
                self.counts.transactions += u64::from(writes > 0);
                self.keep(made);
            }
            // It would be the same for each of them. What writes nothing is still possible.
            Err(WriteError::Unavailable(error)) => {
                tracing::warn!(requests = writes, %error, "nothing can be written");
                let (failed, possible): (Vec<_>, Vec<_>) =
                    said.into_iter().partition(|(_, writes)| *writes);
                for (said, _) in &failed {
                    self.settle(said, Err(Refusal::Failed));
                }
                for (said, _) in possible.into_iter().rev() {
                    self.singly.push_front(said);
                }
                self.fail_trades(made.swaps);
            }
            // One of them is in the way, and the others need not suffer for it.
            Err(_) if said.len() > 1 => {
                self.counts.fallbacks += 1;
                for (said, _) in said.into_iter().rev() {
                    self.singly.push_front(said);
                }
            }
            Err(error) => {
                let result = match error {
                    WriteError::Repeated => Ok(()),
                    WriteError::NotOwner => Err(Refusal::NotOwner),
                    _ => Err(Refusal::Failed),
                };
                if matches!(error, WriteError::Refused(_)) {
                    tracing::error!(%error, request = ?said[0].0.message, "a request does not fit what is stored");
                }
                // What is in memory may be wrong: read it again.
                if matches!(error, WriteError::Refused(_) | WriteError::Repeated) {
                    for character in made.characters.keys() {
                        self.forget(*character);
                    }
                }
                for (said, _) in &said {
                    self.settle(said, result);
                }
                self.fail_trades(made.swaps);
            }
        }
    }

    /// A draft is written: it is the truth now, and everybody may know.
    fn keep(&mut self, made: Made) {
        for (id, held) in made.characters {
            match held {
                Some(held) => drop(self.characters.insert(id, held)),
                None => drop(self.characters.remove(&id)),
            }
        }
        for (id, deal) in made.deals {
            match deal {
                Some(deal) => drop(self.deals.insert(id, deal)),
                None => drop(self.deals.remove(&id)),
            }
        }
        self.answers.new.extend(made.answers);
        self.replies.extend(made.replies);
        (self.last_deal, self.last_version) = (made.last_deal, made.last_version);
        self.counts.requests += made.counts.requests;
        self.counts.repeated += made.counts.repeated;
        self.counts.refused += made.counts.refused;
    }

    /// Answers a request that was not written, or was long ago.
    fn settle(&mut self, said: &Said, result: Result<(), Refusal>) {
        let (Origin::Core(core), Some(ToKeeper::Ask(ask))) = (&said.from, &said.message) else {
            return;
        };
        if is_final(&ask.act, result) {
            self.answers.new.insert(ask.id, result);
        }
        self.counts.refused += u64::from(result.is_err());
        let answer = FromKeeper::Answer {
            id: ask.id,
            character: ask.character,
            epoch: ask.epoch,
            result,
            change: None,
            repeated: result.is_ok(),
        };
        self.replies.push((core.clone(), answer));
    }

    /// A trade that both have confirmed cannot be written: it is over.
    fn fail_trades(&mut self, deals: Vec<u64>) {
        for deal in deals {
            self.singly.push_back(Said {
                from: Origin::Own(Own::Over(deal, TradeClosed::Failed)),
                message: None,
                looked: false,
            });
        }
    }

    /// Drops a character from memory. Whoever needs it next has it read.
    fn forget(&mut self, character: Uuid) {
        let Some(held) = self.characters.remove(&character) else {
            return;
        };
        let deal = held.deal.and_then(|id| Some((id, self.deals.remove(&id)?)));
        let Some((id, deal)) = deal else { return };
        for player in deal.players {
            let owner = if player == character {
                held.owner.as_ref()
            } else {
                let other = self.characters.get_mut(&player);
                other.and_then(|other| {
                    other.inventory.unlock_all();
                    other.deal = None;
                    other.closed = Some((id, Some(TradeClosed::Failed)));
                    other.owner.as_ref()
                })
            };
            if let Some(owner) = owner {
                let news = TradeNews::Closed {
                    deal: id,
                    reason: Some(TradeClosed::Failed),
                };
                let reply = FromKeeper::Trade {
                    character: player,
                    news,
                };
                self.replies.push((owner.core.clone(), reply));
            }
        }
    }

    /// The answer to a lookup. `Ok(None)`: there is no such character.
    pub fn looked_up(&mut self, lookup: Lookup, result: Result<Option<Stored>, String>) {
        let character = lookup.character;
        let Some(mut waiting) = self.parked.remove(&character) else {
            return;
        };
        let error = match result {
            Ok(Some(stored)) => match self.characters.get_mut(&character) {
                // What it has is in memory already, and possibly newer there.
                Some(held) => {
                    held.owner = stored.owner;
                    None
                }
                None => self.remember(character, stored).err(),
            },
            Ok(None) => Some(EnterError::NotFound),
            Err(error) => {
                tracing::warn!(%character, %error, "could not read a character");
                Some(EnterError::Unavailable)
            }
        };
        if let Some(error) = error {
            for said in waiting {
                self.unknown(&said, error);
            }
            return;
        }
        // Only the first is sure to be older than what was read.
        if let Some(first) = waiting.front_mut() {
            first.looked = true;
        }
        for said in waiting.into_iter().rev() {
            self.ready.push_front(said);
        }
    }

    fn remember(&mut self, character: Uuid, stored: Stored) -> Result<(), EnterError> {
        let broken = |_| EnterError::Broken;
        let inventory = Inventory::restore(LAYOUT, stored.items).map_err(|error| {
            tracing::error!(%character, %error, "the stored items make no sense");
            EnterError::Broken
        })?;
        self.last_rev = micros().max(self.last_rev + 1);
        let held = Held {
            name: stored.name,
            owner: stored.owner,
            inventory,
            gold: u64::try_from(stored.gold).map_err(broken)?,
            rev: self.last_rev,
            deal: None,
            closed: None,
        };
        self.characters.insert(character, held);
        Ok(())
    }

    /// Answers a message about a character that could not be read.
    fn unknown(&mut self, said: &Said, error: EnterError) {
        let Origin::Core(core) = &said.from else {
            return;
        };
        if let Some(ToKeeper::Enter {
            character, epoch, ..
        }) = said.message
        {
            let reply = FromKeeper::Entered {
                character,
                epoch,
                result: Err(error),
            };
            self.replies.push((core.clone(), reply));
        }
        let refusal = match error {
            EnterError::NotFound | EnterError::NotOwner => Refusal::NotOwner,
            EnterError::Unavailable | EnterError::Broken => Refusal::Failed,
        };
        self.settle(said, Err(refusal));
    }
}

impl Draft<'_> {
    pub fn held(&self, character: Uuid) -> Option<&Held> {
        match self.made.characters.get(&character) {
            Some(held) => held.as_ref(),
            None => self.characters.get(&character),
        }
    }

    pub fn held_mut(&mut self, character: Uuid) -> Option<&mut Held> {
        let known = || self.characters.get(&character).cloned();
        let held = self.made.characters.entry(character).or_insert_with(known);
        held.as_mut()
    }

    pub fn deal(&self, id: u64) -> Option<&Deal> {
        match self.made.deals.get(&id) {
            Some(deal) => deal.as_ref(),
            None => self.deals.get(&id),
        }
    }

    pub fn set_deal(&mut self, id: u64, deal: Option<Deal>) {
        self.made.deals.insert(id, deal);
    }

    /// Tells the owner of a character something about it.
    pub fn tell(&mut self, character: Uuid, message: FromKeeper) {
        let owner = self.held(character).and_then(|h| h.owner.as_ref());
        if let Some(core) = owner.map(|o| o.core.clone()) {
            self.made.replies.push((core, message));
        }
    }

    /// The character that has to be read first, if a message cannot be handled
    /// without.
    fn unknown(&self, said: &Said, parked: &HashMap<Uuid, VecDeque<Said>>) -> Option<Uuid> {
        let (character, epoch) = match said.message.as_ref()? {
            // It ends deals and forgets, which needs no reading.
            ToKeeper::Present(_) | ToKeeper::Leave { .. } | ToKeeper::End { .. } => return None,
            ToKeeper::Enter {
                character, epoch, ..
            } => (*character, *epoch),
            ToKeeper::Ask(ask) => (ask.character, ask.epoch),
        };
        // Behind those that came before it.
        if parked.contains_key(&character) {
            return Some(character);
        }
        let Some(held) = self.held(character) else {
            return Some(character);
        };
        let known = held.owner.as_ref().map(|o| o.epoch);
        // Whoever says that it is a later owner may be right.
        let later = known.is_none_or(|known| epoch > known);
        (later && !said.looked).then_some(character)
    }

    fn carry_out(&mut self, said: &Said) -> Option<Write> {
        match (&said.from, &said.message) {
            (Origin::Own(Own::Over(deal, reason)), _) => {
                self.end(*deal, [Some(*reason); 2]);
                None
            }
            (Origin::Own(Own::Lost(core)), _) => {
                self.keep_only(core, &HashSet::new());
                None
            }
            (Origin::Core(core), Some(message)) => self.heed(core, message),
            (Origin::Core(_), None) => None,
        }
    }

    fn heed(&mut self, core: &Arc<str>, message: &ToKeeper) -> Option<Write> {
        match message {
            ToKeeper::Present(present) => {
                self.keep_only(core, &present.iter().copied().collect());
                None
            }
            ToKeeper::Enter {
                character,
                epoch,
                fresh,
            } => {
                let result = self.enter(core, *character, *epoch, *fresh);
                let reply = FromKeeper::Entered {
                    character: *character,
                    epoch: *epoch,
                    result,
                };
                self.made.replies.push((core.clone(), reply));
                None
            }
            ToKeeper::Leave { character, epoch } => {
                let owner = self.held(*character)?.owner.as_ref();
                if owned_by(owner, core, *epoch) {
                    self.leave(*character);
                }
                None
            }
            ToKeeper::End {
                character,
                epoch,
                deal,
                own,
                others,
            } => {
                let owner = self.held(*character)?.owner.as_ref();
                if owned_by(owner, core, *epoch) {
                    self.end_by(*deal, *character, *own, *others);
                }
                None
            }
            ToKeeper::Ask(ask) => {
                let known = self.made.answers.get(&ask.id).copied();
                if let Some(result) = known.or_else(|| self.answers.get(ask.id)) {
                    self.made.counts.repeated += 1;
                    self.answer(core, ask, result, None, true);
                    return None;
                }
                self.made.counts.requests += 1;
                let before = self.held(ask.character).map(|h| h.rev);
                let (replies, swaps) = (self.made.replies.len(), self.made.swaps.len());
                let planned = if ask.withdrawn {
                    Err(Refusal::Failed)
                } else {
                    self.serve(core, ask)
                };
                let (result, write) = match planned {
                    Ok(write) => (Ok(()), write),
                    Err(refusal) => {
                        self.made.counts.refused += 1;
                        (Err(refusal), None)
                    }
                };
                if is_final(&ask.act, result) {
                    self.made.answers.insert(ask.id, result);
                }
                // What the asking core has to know of its own character goes along with the
                // answer.
                let held = self.held(ask.character);
                let own = held.is_some_and(|h| owned_by(h.owner.as_ref(), core, ask.epoch));
                let changed = held.map(|h| h.rev) != before;
                let mut change = None;
                if own && changed && self.made.swaps.len() == swaps {
                    let mine = |(to, reply): &(Arc<str>, FromKeeper)| {
                        let about = matches!(reply, FromKeeper::Changed { character, .. } if *character == ask.character);
                        about && to == core
                    };
                    let at = self.made.replies[replies..].iter().position(mine);
                    if let Some(at) = at {
                        let (_, reply) = self.made.replies.remove(replies + at);
                        if let FromKeeper::Changed { change: found, .. } = reply {
                            change = Some(found);
                        }
                    }
                }
                self.answer(core, ask, result, change, false);
                write
            }
        }
    }

    fn answer(
        &mut self,
        core: &Arc<str>,
        ask: &keeping::Ask,
        result: Result<(), Refusal>,
        change: Option<Change>,
        repeated: bool,
    ) {
        let answer = FromKeeper::Answer {
            id: ask.id,
            character: ask.character,
            epoch: ask.epoch,
            result,
            change,
            repeated,
        };
        self.made.replies.push((core.clone(), answer));
    }

    fn enter(
        &mut self,
        core: &str,
        character: Uuid,
        epoch: i64,
        fresh: bool,
    ) -> Result<Standing, EnterError> {
        let held = self.held(character).ok_or(EnterError::Unavailable)?;
        if !owned_by(held.owner.as_ref(), core, epoch) {
            return Err(EnterError::NotOwner);
        }
        if let Some(deal) = held.deal.filter(|_| fresh) {
            self.end_by(deal, character, None, TradeClosed::PartnerLeft);
        }
        let held = self.held(character).ok_or(EnterError::Unavailable)?;
        let deal = held
            .deal
            .and_then(|id| self.deal(id)?.seen_by(id, character, self));
        Ok(Standing {
            rev: held.rev,
            items: held.inventory.items().map(ItemState::from).collect(),
            gold: held.gold,
            deal,
            closed: held.closed,
        })
    }

    /// A character is not in the game any more.
    fn leave(&mut self, character: Uuid) {
        if let Some(deal) = self.held(character).and_then(|h| h.deal) {
            self.end_by(deal, character, None, TradeClosed::PartnerLeft);
        }
        self.made.characters.insert(character, None);
    }

    /// Lets go of all characters of a core but these.
    fn keep_only(&mut self, core: &str, present: &HashSet<(Uuid, i64)>) {
        let known = self.characters.keys().chain(self.made.characters.keys());
        let gone: HashSet<Uuid> = known
            .copied()
            .filter(|id| {
                let owner = self.held(*id).and_then(|h| h.owner.as_ref());
                owner.is_some_and(|o| *o.core == *core && !present.contains(&(*id, o.epoch)))
            })
            .collect();
        for character in gone {
            self.leave(character);
        }
    }

    /// Replaces what a character has, and tells its owner. The locks stay with
    /// the caller.
    pub fn replace(&mut self, character: Uuid, inventory: Inventory, gold: u64) {
        let Some(held) = self.held_mut(character) else {
            return;
        };
        let old = std::mem::replace(&mut held.inventory, inventory);
        if held.gold == gold && old.items().eq(held.inventory.items()) {
            return;
        }
        held.gold = gold;
        held.rev += 1;
        let upserts = held.inventory.items();
        let upserts = upserts.filter(|item| old.get(item.id) != Some(item));
        let removed = old.items().map(|item| item.id);
        let change = Change {
            rev: held.rev,
            upserts: upserts.map(ItemState::from).collect(),
            removed: removed
                .filter(|id| held.inventory.get(*id).is_none())
                .collect(),
            gold,
        };
        self.tell(character, FromKeeper::Changed { character, change });
    }

    /// What a balance becomes. None: that cannot be.
    pub fn balance(gold: u64, delta: i64) -> Option<u64> {
        gold.checked_add_signed(delta).filter(|g| *g <= MAX_GOLD)
    }

    pub fn rules(&self) -> impl Fn(protocol::ItemId) -> rules::TemplateRules + '_ {
        |template| template_rules(self.data, template)
    }
}
