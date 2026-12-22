# Observable behaviour of chat and social

For gateway, client and bot authors. The contract is `crates/protocol/src/social.rs`
and architecture section 16; this file adds what the services actually do.

## Gateway link (`proto/edge.proto`)
- Send `Hello` first, within 5 s. A new link with the same `gateway_id` ends the older one.
- After a link breaks, sessions stay online for 5 s; after a reconnect there are 5 s
  from `Hello` to announce them again. Events in between are lost, but each `Online`
  triggers a fresh `State`.
- A request counts only if its session was announced on that link; otherwise the answer
  is `RequestFailed{NotInWorld}` / `ChatRejected{NotInWorld}`.
- Malformed payloads, payloads over 1024 bytes and requests sent to the wrong service
  are silently ignored.
- A newer session for the same character replaces the old one without friend notices.
- Social queues up to 32 requests per character (then `Unavailable`); one request is
  given up after 10 s.
- `WatchParties`: snapshot first, then one update per character whose party changed;
  repeated values are possible; reconnect when the stream ends.

## Social
- A notice normally arrives before the matching `State`. Several quick changes may
  produce one `State`: wait for a state that matches, not for a count.
- Successful `FriendAdd/Remove`, `IgnoreAdd/Remove`: only a `State` to the requester.
- Successful invite: the inviter gets no event; the target gets `PartyInvited` /
  `GuildInvited`. Inviting someone who ignores you: no error, no event.
- Invitations last 60 s. Re-inviting within 10 s is accepted silently without notifying
  again. At most 10 open invitations per player (`ListFull` to the inviter). They end
  when the target goes offline or ignores the inviter, when the inviter sends
  `PartyLeave` (party only), and when social restarts. Accepting answers `NoInvite` if
  the inviter does not lead the party / guild any more.
- Accept: every member including joiner and inviter gets `PartyJoined` /
  `GuildJoined{joiner}`, then `State`. After `GroupFull` / `AlreadyInGroup` /
  `AlreadyInGuild` the invitation stays open.
- Decline: only the inviter gets `...InviteDeclined{decliner}`.
- `GuildCreate`: the creator gets `GuildJoined{self}`, then `State`.
- Leave or kick: all previous members including the one who left get `...Left` /
  `...Kicked`; if the party dissolves the last member also gets `PartyDisbanded`.
  A change of leader shows only in `State`.
- `FriendOnline` / `FriendOffline` go only to online players who list that character.
  A map change sends only `State`.
- Going offline does not leave a party or guild. Members are listed in joining order;
  friends and ignores alphabetically.

Error order:

| Request | Checks, in order |
|---|---|
| `PartyInvite` | `NotLeader`, `GroupFull`, `SelfTarget`, `NoSuchPlayer`, `Offline`, `AlreadyInGroup`, `ListFull` |
| `GuildInvite` | `NotInGuild` after the inviter's `NotLeader`/`GroupFull` checks, otherwise the same |
| Kick | `SelfTarget`, `NoSuchPlayer`, `NotInParty`/`NotInGuild`, `NotLeader`, then `NoSuchPlayer` if not a member |
| `PartyAccept` | `NoInvite`, `AlreadyInGroup`, `GroupFull` |
| `GuildAccept` | `NoInvite`, `AlreadyInGuild`, `GroupFull` |
| `GuildCreate` | `InvalidName`, `AlreadyInGuild`, `NameTaken` |

## Chat
- Check order: text rules (`InvalidText`, not counted), then the rate limit, then the
  channel. Any valid text counts towards the limit even if the channel refuses it.
- Rate limit: 5 messages in any 5 s per character; re-entering the world does not reset it.
- Whisper: the target gets `Whisper`, the sender `WhisperTo{stored name}`. Unknown,
  offline and ignoring all answer `NoSuchPlayer`. Whispering yourself is allowed.
- **In doubt, chat does not deliver.** Party, guild and whisper messages are delivered
  only on group and ignore data that chat has read from social and that is certain to be
  current. They may wait briefly (normally milliseconds, about 4 s at most) while a
  reported change is read, then they are delivered or refused with `Unavailable`:
  - Party/guild: refused if the data of the sender or of any online member is not certain.
    A member that chat does not know of yet misses the message.
  - Whisper: refused if the target's data is not certain. `NoSuchPlayer` otherwise as above.
- Social down (or chat has just started and is not connected to it): party, guild and every
  whisper answer `Unavailable` at once, because a kick or an ignore could go unseen. This
  ends by itself, at most about 10 s after social is back.
- Global and map never wait and work without social, with the last known ignore lists. A
  player whose ignore list is unknown, or changed but not readable, receives no global or
  map messages except its own (normally only for milliseconds after its first login). The
  sender is not told. If chat starts while social is
  down, nobody hears anybody until social is back.

## Test help
`services/social/edge-link` has a `fake-gateway` feature: a scripted gateway for tests.

## Gateway: social stream as the client sees it
- Open it after `HelloOk` and send a frame at once (`Refresh` is fine); the gateway only
  sees the stream after the client's first frame, and no events arrive before that.
- Up to 256 events wait for a client that has not opened the stream or reads slowly;
  beyond that the oldest are dropped.
- Not in the world: `ChatRejected{NotInWorld}` / `RequestFailed{NotInWorld}`. Service
  down: the same two with `Unavailable`. A service that accepts requests but never
  answers leaves them unanswered.
- 10 requests per second, burst 20; excess is ignored silently, sustained flooding ends
  in `Kicked{RateLimited}`. A malformed frame or one over 1,024 bytes ends in
  `Kicked{ProtocolViolation}` on the gameplay stream.
- Only one social stream at a time; closing it does not end the game and a new one may
  be opened.
- Events from chat and from social have no fixed order between them.

## Gateway: map change as the client sees it
- A second `EnteredWorld` arrives with no `LeftWorld` before it. Forget all entities and
  restart input numbers at `next_input_seq`. A movement datagram from the old map may
  still arrive: ignore unknown entity ids.
- Between the maps, game messages and movement are ignored, `EnterWorld` gets
  `AlreadyInWorld`, chat keeps working. `LeaveWorld` is remembered and reaches the new core as
  `Logout` right after the `EnteredWorld`; `CancelLogout` before that takes it back.

| Failure | What the client sees |
|---|---|
| No live core for the map, or account busy | Nothing; the player stays where they are |
| Destination refuses after the ownership change | `LeftWorld{TransferFailed}`, back on the old map |
| New core refuses or does not answer the attach within 10 s | `LeftWorld{TransferFailed}`, already on the new map |
| Source core dies during the transfer | `LeftWorld{CoreUnavailable}` |

After any `LeftWorld` the connection stays open and `EnterWorld` works again (it may
answer `Unavailable` until a core for that map is running).

## World: notes for the core
- Allow at least 12 s for `TransferCharacter` (milliseconds normally, about 6 s when the
  destination hangs).
- `still_owner = true` is also the answer when the account is busy for 0.5 s; keep
  handling `EvictCharacter` while a transfer is pending.
- If one core hosts both maps, `AdmitCharacter` arrives with the new epoch while the
  frozen old copy is still loaded. `AdmitCharacter` can also arrive while an outdated
  copy is loaded: replace that copy.
- World answers with an error for non-finite positions or an unknown character.
- A stall of world itself (paused container, frozen host; more than 2 s without running)
  does not count as silence of the cores. As after a restart of world, each core has 6 s to
  be heard again; until then `EnterWorld` for its characters answers `Unavailable` and
  transfers to its maps are refused (`still_owner`). A core with the same `boot_id` keeps
  its characters, whether it sends a heartbeat or registers again, even after the 6 s,
  except for characters that have entered another core meanwhile.
