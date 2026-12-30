# Decisions

Choices that fill gaps in the brief or depart from it, with the reason.

1. **Loot drops become items only when picked up.** A drop on the ground
   lives in the core's memory; the item row and its audit row are created in
   one transaction at pick-up, keyed by the drop's id (`minted_from`,
   unique). Reason: a core killed mid-loot can then never leave an item
   without owner or create one twice. Cost: drops on the ground are lost if
   the core crashes.

2. **Gateway to core traffic uses one gRPC stream per gateway per core**,
   including movement. Movement between client and gateway is unreliable
   datagrams as required; between gateway and core it rides the reliable
   internal stream. Reason: both sit on the same private network, and it
   keeps tonic as the only service-to-service transport.

3. **Gameplay payloads cross gRPC as opaque postcard bytes** rather than
   being redefined in protobuf. Reason: one definition of client messages
   (the `protocol` crate); the core still validates them itself.

4. **Text keys (`"wolf"`, `"rusty_sword"`) identify data entries** in files,
   the database and the protocol. Reason: readable data and audit rows;
   the size cost is negligible at this scale.

5. **TOML for data files.** Reason: easy to edit by hand without knowing Rust.

6. **sqlx without compile-time query macros.** Reason: the workspace and the
   Docker image build without a running database. Queries are exercised by
   integration tests instead.

7. **Health checks are a `healthcheck` argument of each binary** (asking its
   own gRPC health service). Reason: the runtime images stay minimal, with no
   curl or shell tooling needed.

8. **The development CA's private key is discarded** after signing the
   server certificate. Reason: a trusted root whose key does not exist cannot
   be misused. Cost: adding a host name means regenerating all three files.

9. **protoc is found through a local, uncommitted `.cargo/config.toml`** on
   the development machine (`PROTOC=...`), because shells opened before the
   install do not see the new PATH entry. In Docker it comes from the
   distribution package.

10. **Destroying an item is part of the MVP** (not listed in the brief).
    Reason: without stacking, a 30-slot bag fills up during play and there
    would be no way to make room.

## Phase 2

11. **Chat and social reach the client over a second QUIC stream through the
    gateway**, and the gateway talks to both over one generic gRPC link.
    Reason: when chat or social is down the game stream is untouched, so
    combat continues.

12. **The world service performs a map change in one database statement**
    (owner, map, position, version + 1), after the old core has saved and
    frozen the character and before the new core admits it. Reason: at every
    instant exactly one core owns the character; any failure leaves it on the
    old map or on the new one, never both or neither.

13. **Gold offered in a trade is reserved.** While it is offered it cannot be
    spent in the shop. Reason: the trade can then never fail for lack of gold
    after both confirmed.

14. **After a map change, cooldowns are counted from the last save**, which
    can make a skill available slightly later than it should be, never
    earlier. Reason: a portal must not be a way to reset cooldowns.

15. **Potions stack; other items do not.** A stack is one item row with a
    quantity, and the audit records quantity changes.

16. **An invitation to someone who ignores you is dropped silently.** Reason:
    the sender must not learn who ignores them.

17. **Chat fails closed when social is down.** Global and map chat keep
    working; party, guild and whisper chat are refused until social is back.
    Reason: the adversarial review showed that with outdated group or ignore
    data a kicked member could still read party chat and an ignored player
    could still whisper. Privacy was chosen over availability.

18. **The Kani proof covers the trade state machine in `crates/rules`**, not
    the database code around it. The database side is covered by the checks
    that break trades off at every stage and compare totals with the audit.

19. **Long checks run once, at the end of a phase**, on the user's
    instruction during phase 2, instead of after every change.

20. **Leaving takes 5 seconds and is impossible in combat** (user decisions
    after the first playtests; first 10 seconds, then 5). A logout is
    refused in combat, takes 5 seconds otherwise and is cancelled by an
    attack. A character whose client is closed or disconnected, or whose
    player chose "Quit now", stays in the world for the full 5 seconds and
    can die. This replaces the earlier behaviour, where a disconnect saved
    the character at once.

21. **Numbers identify everything; text keys live only in the data files**
    (user decision, 2026-12-26, in preparation for quests and scripting).
    Every kind of thing the game knows (items, monsters, NPCs, townsfolk,
    skills, maps, activities, and later quests) has a numeric id of fitting
    size. Protocol, server state and database use only that number. Each
    thing has one data holder object, loaded from the data folder, which
    carries the number, the text key, the display name and its values such
    as balancing; the text key is never sent over the network. Data files
    may refer to each other by text key; the loader turns that into numbers
    and refuses unknown keys. The number is written in the data file, never
    derived from the order of entries, and is never reused, because the
    database stores it. The data holders are meant to be edited in the
    editor later and to take balancing from imported spreadsheets. This
    replaces the earlier use of text keys as identifiers.

22. **NPC interactions and quests are node graphs ("stories"), not scripts**
    (user decision, 2026-12-26). They are drawn in the editor, saved one
    per file in `data/stories`, and run only by the server. There is no
    scripting language: what a graph cannot express gets a new node kind
    in Rust. A general scripting language (Luau was considered) can still
    be added as a node later. See `docs/story-graphs.md`.

23. **`characters.progress_rev` numbers every stored state of experience,
    quests and story variables.** A write needs a higher number than the
    stored one, so a save that arrives late cannot reopen a finished quest
    and a repeated exchange changes nothing. Everything a story hands out
    goes through one exchange transaction together with the quest steps
    that follow it directly.

24. **Assets made in the editor are identified by a random id** (user
    decision, 2026-12-26). Components of the interface and of maps, effects
    and pieces of stories have a random uuid in their own file. It is made
    with the asset, never changes, and is unique over all kinds. Whatever
    uses an asset names the id; the name beside it is a label for people and
    is never used to find anything. Names were given up for this because a
    file that is renamed or moved outside the editor broke every use of it.
    Running numbers as in decision 21 do not fit either: there is no counter
    that several sessions and people share, so two of them would give the same
    number to different assets. Decision 21 stays as it is for everything that
    is on the network or in the database, where numbers are small and permanent.
    The price: a file copied by hand has the id of its original. That is found
    when the files are read, and both files are named. The files of import
    settings (`.meta`) have no identity: pictures, models and sounds are still
    named by their paths.

25. **One service, the keeper, has and writes what characters own** (user
    decision, 2026-12-30). With nine cores on one map the right to write items moved
    at every crossing of a border, players on different cores could not trade, and
    every core had connections of its own to the database. Now cores ask the
    keeper over gRPC, and it answers when a change is written. Every change is
    written at once, never later from memory: losing a few seconds of position in
    a crash is fine, losing an item is not. To spare the database, whatever comes
    within 20 ms is one transaction. The price is about 35 ms for each action with
    items, and one process that everybody needs: without it the world goes on, but
    nobody can loot, trade or enter. It can be divided by character later; a
    trade between two of its parts would then need a protocol of its own.
