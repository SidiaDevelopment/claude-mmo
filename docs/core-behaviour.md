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

## Leaving in combat
- A character leaves the map as soon as the gateway reports it gone: at once
  for `LeaveWorld` or a closed connection, after up to 15 s for a connection
  that just goes silent. Until then it can be hit and killed.
- It is saved with the position and health of that moment and comes back with
  exactly those; it does not regenerate while away. A monster that loses its
  only target walks home and heals.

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
