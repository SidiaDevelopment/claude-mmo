# Core behaviour notes for client and bot authors

Observable details of the core that the protocol types alone do not tell you.

## Movement
- The first `next_input_seq` of every entry is 1. A player earns one input per
  tick and can bank up to 8; inputs over budget are consumed without moving
  (the ack still advances). Leaving and entering again does not refill the
  bank: it continues as if the character had stayed. A `MoveInputs` with more
  than 4 inputs is ignored entirely.
- A `MoveUpdate` with an ack is sent to every attached player every tick. An
  entity that stops stays in the updates for 5 more ticks.

## Order of messages
- Within one tick: `Spawn`s, then events in the order they happened, then
  `Despawn`s, then the `MoveUpdate`.
- `ActionRejected`, `InventoryChanged`, `Stats` and `ItemResult` are sent at
  once, ahead of these.
- An event can name an entity you were never told about, because you only see
  the other party. Ignore unknown ids.
- Kill: `Spawn` of the loot, `Attack` with `target_hp` 0, `Died`, `Despawn` of
  the monster. The loot appears before the death.
- Successful pick-up: `InventoryChanged`, then `Despawn` of the drop. There is
  no separate success message.
- Equip or unequip: `InventoryChanged`, `Stats`, `ItemResult`. Others get
  `Appearance`; you do not get your own.

## Combat
- Distances are measured centre to centre.
- `StartAttack` out of range is accepted and waits. The first hit is immediate
  once in range. Stopping or switching target does not reset the swing timer.
- Auto-attack ends when the target dies or leaves view, when you die, or when
  you attach again.
- `UseSkill` checks in this order: `WrongState`, `UnknownSkill`,
  `InvalidTarget`, `OnCooldown`, `OutOfRange`. It does not start auto-attack,
  and its cooldown is separate from the swing timer.
- Only monsters can be attacked. `StopAttack` is never refused.
- Regeneration (`Health` event) starts 8 s after the last hit dealt or taken,
  then every 5 s.
- Skill cooldowns, the swing timer and the regeneration timer continue across
  leaving and entering again. `EnteredWorld` does not carry them, so a client
  that re-enters may get `OnCooldown` for a skill it shows as ready. Only a
  core restart forgets them.

## Death
- A dead player still receives everything in view and its `MoveAck`s. Its
  inputs are acknowledged but do not move it.
- Attack, skill and pick-up give `WrongState`. Item operations still work.
- `Respawn` while alive gives `WrongState`. A success sends `Respawned` to
  everyone who sees the player.
- Players who are dead when they log out are still dead when they return.

## Leaving the world
- `Logout` starts a countdown of `[logout] seconds` (10; `LOGOUT_SECONDS` of the core
  replaces it, empty means not set, 0 means at once): `Started`. Repeating it during the
  countdown changes nothing and is not answered. The dead can log out too.
- In combat, that is within `combat_seconds` (5) after a hit was dealt or received, the
  answer is `InCombat`. This includes the hit one has just died of, and it outlasts
  leaving and entering again, but not a portal to a map on another core.
- The countdown ends with `Cancelled`: `Combat` for any damage dealt or received,
  `Requested` for `CancelLogout` (without a countdown that is ignored), `MapChange` for
  stepping into a portal, even if the transfer then fails. A `Logout` during a transfer
  is answered with `Cancelled { MapChange }` as well. Walking, trading and using items
  do not cancel it. A new session (`Attach`) silently ends it.
- When it runs out, an open trade ends (`PartnerLeft` for the other) and the character
  disappears from the map. `Dropped LOGGED_OUT` follows once it is saved, so it comes
  late if the database is slow. Requests sent in between are ignored.
- Without a client (`Detach`, or the gateway's link broke) a character stays for the
  same time, counted from that moment, in combat or not. It stops walking and attacking,
  its open trade ends at once, and requests still waiting in its queue are dropped; one
  that is being written is finished. It is visible, regenerates, can be hit and can die.
  After a broken link it stays at least 5 s, so that the gateway can come back.
- `Attach` at the same epoch ends the wait: the player goes on with the same entity.
  Eviction and shutdown save and unload at once, with or without a countdown. So does a
  `Detach` during a portal transfer, when the character is out of the game already.
- A character is saved with the position and health of the moment it leaves the map and
  comes back with exactly those (dead if it was killed); it does not regenerate while
  away. A monster that loses its only target walks home and heals.

## Monsters
- Idle monsters look for players every 0.2 s.
- On giving up, a monster heals to full at once (`Health`) and forgets all
  damage. Until it is home it cannot be hurt or provoked: auto-attack waits,
  and skills give `InvalidTarget`.
- A respawned monster is a new entity id at a new random spot in its spawner.

## Loot
- The owner is whoever removed the most health; on a tie, whoever hit first.
- `PickUp` checks in this order: `WrongState`, `InvalidTarget`, `NotYours`,
  `OutOfRange`, `Busy`, `BagFull`.
- `Busy` means the drop is already being picked up, the queue is full, or the
  database failed. The drop stays, so try again.
- A drop does not expire while it is being picked up.

## Items
- One operation runs at a time per character and 8 more may wait. Beyond that
  the answer is `Busy`.
- Every `Item` request gets exactly one `ItemResult`, unless the session ends
  first.
- An operation takes about 100-150 ms from request to answer.
- Moving an item to the slot it is already in returns `Ok` with no
  `InventoryChanged`.
- Equipped items must be unequipped before they can be moved or destroyed
  (`WrongLocation`).
- `Failed` means nothing changed.
- The id of an item is the id of the drop it was created from.

# Phase 2 additions

Where these differ from the sections above, these apply.

## Order of messages
- Within one tick: `Spawn`s, then events in the order they happened, then your own
  `Stats` if they changed, then `Despawn`s, then the `MoveUpdate`.
- Sent at once, ahead of these: `ActionRejected`, `InventoryChanged`, `ItemResult`,
  `ShopResult`, `GoldLooted`, all `Trade` events, and the `Stats` that belong to an
  item or gold change.
- Skill: `SkillUsed`, then an `Attack` per target or a `Health`, then `Stats` with the
  new mana.
- Kill with reward: `Attack`, `Died`, `XpGained`, `LevelUp`, `Health`, `Stats`.
  `GoldLooted` and another `Stats` follow when the gold is stored.
- `XpGained`, `GoldLooted` and `Stats` are private. `LevelUp` and `Health` go to
  everyone who sees the player.
- Buy or sell: `InventoryChanged`, `Stats`, `ShopResult`.
- Potion: `InventoryChanged`, `ItemResult`, then with the next tick `Health` and/or
  `Stats`.
- Equipment that changes the maximum health also sends `Health` to everyone near.
  `Appearance` is only sent for the weapon.

## Combat
- `UseSkill` checks: `WrongState`, `UnknownSkill`, `SafeZone`, `InvalidTarget`,
  `OnCooldown`, `NotEnoughMana`, `OutOfRange`. A refused skill costs nothing.
- `target` matters only for `damage` skills. `area_damage` hits every monster in range
  except those walking home, and succeeds with nobody there. `heal` works at full
  health and on safe maps.
- A `blast` strikes the place, not the target: who has walked away is not hit. It still
  strikes when its caster has died, but not when the caster has left the map.
- `StartAttack` checks: `WrongState`, `SafeZone`, `InvalidTarget`.
- A hit on a player is reduced by its defense, but is at least 1.
- Mana returns every 5 s, also in combat and while dead.
- Timers continue across leaving and entering. After a portal to another core, or a
  core restart, every skill, the potion and the swing are blocked for their full time
  counted from the last save. A portal between two maps of one core keeps the exact
  timers. Expect `OnCooldown` after entering.

## Experience and gold
- The loot owner gets the reward if it is still on the map, dead or alive.
- Living members of its party on the same map within 40 m of the kill share:
  total = xp x (1 + 0.10 x (members - 1)), split evenly, rounded down, at least 1.
- Gold goes to the loot owner only.
- If social is down, the last known parties count; if it was never reached, everybody
  is alone.
- A level restores health and mana but does not raise the dead. At level 10 `xp` and
  `xp_next` are 0.
- Gold still being stored when a player leaves can be lost. `GoldLooted` is only sent
  once it is safe.

## Items
- Loot goes onto a stack with room first; then no new item appears, only a larger
  quantity.
- `Use` checks: `WrongState` (dead), `NoSuchItem`, `NotUsable`, `OnCooldown`, then the
  place of the item. All potions share 8 s. Dying before the potion is stored wastes it.
- Items in an open trade offer answer `Busy` to everything.
- Item, shop, pick-up and trade offer/confirm requests share one queue: one runs, 8 wait.
- An item created by a pick-up has the id of its drop.

## Shop
- Any NPC that sells something also buys. Reach is 4 m.
- Buy checks: `WrongState`, `InvalidNpc`, `OutOfRange`, `NotSold`, `InvalidQuantity`
  (1 to 99), `NotEnoughGold`, `Busy` (the gold is in your trade offer), `BagFull`.
- Sell checks: `WrongState`, `InvalidNpc`, `OutOfRange`, `InvalidItem` (unknown,
  equipped or worthless), `InvalidQuantity`; `Busy` if it is in an offer. The price per
  unit is a quarter of the value rounded down, at least 1.
- `Failed` means nothing changed. Every request gets one `ShopResult` unless the
  session ends.

## Trading
- `Invite` checks: `WrongState`, `InvalidTarget`, `OutOfRange` (5 m), `Busy` (either is
  already invited or trading). Success sends nothing to the inviter; the other gets
  `Invited`.
- `Accept` needs 5 m again; `OutOfRange` leaves the invitation open. Both get `Opened`,
  then `Updated` with the first version of this trade. Versions do not start at 1: every
  trade starts above all versions that any trade of this core process has had so far, so
  a player never sees a version of an earlier trade again. Clients only echo the version
  of the latest `Updated`; they must not count or assume it.
- `SetOffer` replaces the whole offer. Every accepted `SetOffer` raises the version and
  clears both confirmations; both get `Updated`.
- `Confirm` must carry the current version, otherwise `StaleVersion`. That is also the
  answer to a `Confirm` for an earlier trade that arrives when the next one is open.
- `SetOffer` and `Confirm` wait behind pending operations and belong to the trade that
  was open when they arrived. If that trade has ended when their turn comes, the answer
  is `WrongState`, even if another trade is open by then. The other requests never wait.
- A `SetOffer` names no trade. One sent for an earlier trade that arrives when the next
  is open changes the offer there; nothing is traded before a `Confirm` of that version.
- When both have confirmed and neither has a pending operation, the trade is stored.
  Then each gets `InventoryChanged`, `Stats`, `Closed { Completed }`. From the second
  confirmation on it cannot be cancelled.
- Ends without any change: `Declined`, `Cancelled`, `Expired` (invitation, 30 s),
  `TooFar` (over 10 m), `Died`, `PartnerLeft` (left, disconnected, attached again or
  took a portal; the one who took the portal gets `Cancelled`), `BagFull`, `Failed`
  (could not be stored).
- If the database answer is lost, `Closed` comes after the core has read what is true.
  A player who left meanwhile sees the result on entering.

## Townsfolk
- Where somebody wants to be is decided once a second, by the first of these that applies:
  1. The day has them at home, inside, or at a spot with a roof: there, whatever the weather.
     They keep the activity of the day. Rain wakes nobody.
  2. A thunderstorm at night (18 to 6 h), and they have `storm_at_night`: there.
  3. Rain, and they have `rain`: there. At a shelter they do what the spot says (`doing`).
  4. What the day says. For those on a round (`round`) that is the next spot of the round:
     they stay `round_pause_secs` at each (`cat_pause_secs` for cats). After an
     interruption the round goes on where it was. In 1, a round counts with the spot it is at.
- They always take the shortest way along the lines of their own `routes`, through other
  spots of theirs (or past their door) if there is no direct one, without stopping there.
- The lines are smooth: curves are points a few decimetres apart, with turns of at most 20
  degrees, never through water. They face along the piece of the line they are on; the
  client's own smoothing of the yaw makes one turn of it.
- If the target changes while they walk, they go on to the end of the line they are on or
  turn round to its beginning, whichever makes the whole way shorter, and go on from there.
  They leave the lines only for others (below) and never jump. So whoever is late for an entry of the day
  skips it once the next one begins; every place can be reached from every other.
- Two of them who walk never come closer than 0.5 m to each other, from middle to middle:
  whoever would does not move. So that this is rare, all who walk decide five times a second
  how to go on, one after the other in the order of the file: they look 4 s ahead along
  everybody's lines and choose how far beside their own line they go (up to 0.85 m) and how
  fast (all, half, not at all). Towards each other both keep 0.33 m to the right; others are
  overtaken on the left. They drift aside at up to 0.45 m/s, slowly at first and at the end,
  and never walk faster for it.
- Beside a line they go only where a circle of 0.3 m is free, above the sea and outside of
  the `[[water]]` of the people file. Where there is no room, they wait.
- They pass whoever stands there in the same way, or around them on the short way between a
  step and a place. If somebody is at the step, 0.8 m from it is near enough to go on. Who
  cannot get past waits: after 3 s they squeeze past at 0.38 m, after 6 s at 0.25 m.
- Nobody is stuck for good: who has been held up for 15 s, less what they have walked since,
  walks through whoever is in the way. The real town has not needed it in 60 simulated days.
- Nobody comes out of a door while somebody walks past it.
- The pause at a spot of a round is by chance, but the same for the same person, spot and
  tick: everything they do follows from the clock and the files.
- At a spot each takes a free place; if there is none, the step in front of it or up to
  2.6 m around that, at least 0.4 m from everybody who stands. The move between the step
  and the place is a straight line that may cross things (or goes around somebody). They keep `doing: "walk"` until
  they stand.
- Order: `Doing { "walk" }`, movement, then `Doing` with the activity in the tick in which
  they arrive; the last `MoveUpdate`s carry the final place and yaw. An activity can also
  change without a movement.
- Out of the door: `Spawn` at `home` with `doing: "walk"`, a new entity id every time. Home
  again: `Despawn`, without a `Doing` before it. The same messages come when they enter or
  leave the area of interest, there with whatever they are doing.
- Whoever does `inside` at a spot (the children in school, the innkeeper in the tavern, the
  farmer in his barn in the rain) is in the building and so not in the world, exactly like
  at home: `Despawn` at the spot's step, and `Spawn` there with `doing: "walk"` when they
  leave. No client is ever told `inside`. They take none of the spot's places, so any
  number fits. It does not matter whether the day or the shelter sends them there. If only
  the activity changes at the same spot, they come out or go in by the same door.
- A `Doing` can follow a `Spawn` in the same tick and say the same again.
- Requests that name one are refused: `InvalidTarget` (on a safe map attacks and damaging
  skills are `SafeZone` before the target is looked at), `InvalidNpc`. They block nobody.
- At the start of the core everybody is where the rules say, without walking; whoever is
  inside or at home is not in the world.

## Portals
- A living player whose centre is within the portal's radius is taken along. There is
  no request.
- From then on the character is frozen: inputs are acknowledged without moving, every
  request gives `WrongState`, and nothing can hurt it. Its trade ends.
- Pending item and gold operations finish first (up to 10 s), then it is saved, then
  world is asked (up to 12 s). Normally this takes a fraction of a second.
- Success: the gateway gets `Transferred` and attaches at the new core; the client gets
  a new `EnteredWorld` with a new entity id.
- Refused, or the save failed: the character is free again where it stood, with no
  message. While it stays in the portal it is tried again every 3 s.
- `LeftWorld { TransferFailed }`: enter again. The character is on exactly one of the
  two maps with everything it had.
- A position that is blocked becomes the nearest free one within 10 m, otherwise the
  map's spawn. A position from which one cannot walk to the spawn becomes the spawn.

## Conversations and quests
- `Talk` is answered at once with `TalkLine`, `TalkOptions` or `TalkEnded`, unless an
  exchange of a story is being stored. It is
  ignored, without any answer, if the player is dead, in a trade or logging out, if the
  target is farther than 4 m, is no NPC or person, or has to go on with their day. Only an open trade counts, not
  an invitation to one. A `Talk` during a conversation ends that one first: `TalkEnded`
  comes before the answer to the new one.
- `TalkContinue` and `TalkChoose` that do not fit what the conversation waits for are
  ignored too, and so is an option that is not in the list.
- `TalkEnded` always comes when a conversation ends, whatever ended it: the last line, `TalkLeave`, more
  than 6 m of distance, a hit, death, a portal, logging out, or 60 s without a request of
  the conversation. After leaving the world nothing comes; forget it.
- The merchant's shop: `TalkEnded { shop }`. Shop requests need no conversation and
  work as before.
- Whoever is spoken to turns to the player and does `chat` (`[townsfolk] talking` of game.toml), and
  stays for the conversation, but at most 60 s longer than the day allows. Several players can talk
  to one person; each has a conversation of their own.
- After `EnteredWorld` comes one `Quest` for each quest ever begun, also after a portal.
  Later one comes whenever phase, stage, counts, time or the numbers in its text change.
- Objectives: `kill` counts for all who share the experience of the kill. `collect` is what is in the bag
  (not what is worn) and can go down again until the stage is over. `reach` is a living player within
  3 m of the step of the spot, looked at four times a second; `talk` is speaking to that person.
- Who offers a quest speaks of it only when all quests that it `requires` are done. This is
  looked at when a conversation begins, and again when the quest is to begin; one that is
  active already goes on, whatever it requires. There is no message for it: the topic is not there.
- An entry of a story is offered during one part of its quest (`during`: before it, while it is
  active, in one stage, when that stage is ready, after it). A run that waits, for example behind
  an exchange, does not begin any more if the quest has moved on to another part.
- The conditions of an entry are looked at when it could begin, those of an answer when the
  answers are shown, and not again when one is chosen.
- What a story gives and takes is stored in one transaction together with the
  quest. The conversation waits for it; then come `InventoryChanged`, `Stats`, and what the
  story says next. If the database is away it is tried again every 5 s and nobody is told. A full
  bag or missing items are answers of the story (`failed`), and then nothing has changed.
- Amounts of a story can be worked out (from a variable, the level, a `roll`). That is done once, when
  the exchange is asked for, together with the variables that are set directly after it. Every further
  try to store it uses the same amounts, whatever has changed meanwhile.
- An amount that is not possible (below 0, more than 65535 of an item or 4294967295 gold or
  experience) becomes the nearest that is, and a warning in the log names story, box and number. The
  story goes on, and the player is told nothing.
- A `roll` gives one number for a whole conversation, so what somebody promises is what they pay. The
  next conversation rolls again. A `chance` is rolled anew by each box that asks.
- Texts of the quest log come from the files of the client. The numbers in the text of a stage
  come with `Quest` (`values`, in the order in which they stand in the text).
- Experience of a story is given by the same rules as that of a kill (`XpGained`, `LevelUp`).
- A quest whose stage is no longer in the data is given up on entering: a `Notice` says so, and it
  can be begun again. One whose story is gone is kept in the database but not sent.

### Areas, objects, time, people who follow
- Areas and objects are looked at four times a second. An area counts for a living player, at the
  moment of coming in; whoever is in it already when a stage asks for it has come there.
- `Use` counts within 3 m (`USE_RANGE`) of an object of the same map that is of use to the player at
  that moment, at most twice a second. Everything else is ignored without an answer: an unknown
  object, one far away or of another map, and any use by the dead, in a trade or while logging out.
- `Useful` lists all objects of the map that are of use now, and comes again as a whole when that
  changes. After `EnteredWorld` there are none until it comes.
- The time limit of a stage is a moment of the clock of the server and is stored. It goes on while
  the player is away and while the core is down, and is looked at once a second and on entering.
  `time_left` holds for the moment when the message is sent.
- A `wait` belongs to the visit: leaving, a portal and the end of the core lose it, and what comes
  behind it. So put no `wait` between a reward and the next stage.
- A person begins to follow within 12 m of the player, one player at a time; others are told the
  `busy` text. They walk at up to `[townsfolk] follow_speed` and stop 2 m behind. They have arrived
  when the player is at the place and they are within 6 m.
- They are lost after 20 s at more than 30 m, and at once by a death, a portal or logging out; that is stored.
  They then walk home. After a restart of the core nobody follows and nothing is lost: talking
  to the person begins it again.

### Marks, regard, the party
- `Marks` has only those that changed; who is not named has the mark they had, at first none.
  Marks and useful objects are worked out at most once a second for each player, for those in view, and
  only after something they depend on changed: quests, variables, regard, items, gold, level, who is
  in view, the hour or the weather. A mark is a hint: what can really begin is decided by the talk.
- Regard is a number from -100 to 100 for each person and NPC. The client is not told.
- When a quest with `share` begins, party members on the same map within 30 m who could begin
  it get `QuestOffered` and have 30 s. `AnswerQuest` for a quest that was not offered, or too late, is
  ignored, and everything is looked at again when it is accepted. Offers do not outlive a portal or a reload.

### New stories without a restart
- With `STORY_RELOAD=1` (for whoever writes stories; off otherwise) the core looks at `data/stories`
  every 2 s. Files with a mistake are logged and the old stories stay.
- New ones are taken over between two ticks, once no exchange is being stored. Conversations end,
  offers are gone, and every client gets `StoriesReloaded` and then all quests, marks and
  useful objects again. It has to read its own files again as well.
- A quest in a stage that no longer exists is given up with a `Notice`, as on entering.

### Exactly once
- Everything a player has achieved (`xp`, `level`, quests, variables) has a number, `progress_rev`. Each
  save and each exchange takes the next one. The database accepts only a higher number than it has.
- An exchange is refused as a whole if its number is not higher, so a repeated one changes
  nothing. A save that arrives late cannot bring back the state before a reward.
- If the answer to an exchange is lost, the core reads the number back: if it is that of the
  exchange, it was stored. No save goes out in between that could hide this.
- A story whose exchange was not stored when the core died begins again, and rolls again: nothing of the
  first time was given.
- A story that waits (or was to begin) when the core dies is triggered again on entering. What it did after its
  first exchange and before the end of the core is not repeated: put what must not be lost before
  the exchange, or into a stage.
