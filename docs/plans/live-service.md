# Plan: running the game for other people

**Status: the launcher (step 5) is built, the rest is planned.** Written 2026-12-28 against
`main` at `57777ff`. It covers the patcher, the public website, the admin
panel, and changing the game while it runs. Where it departs from
[architecture.md](../architecture.md), that file is changed in the step that
builds it.

## 1. In short

| Part | What it is |
|---|---|
| **Live switches** | turn off a quest, an item, a drop, a monster, a shop... within seconds, without a restart or a new client |
| **Admin panel** | Next.js, private, talks directly to `world`, `login` and `chat` |
| **Website** | Next.js, public, talks only to `login` |
| **Launcher** | a small Rust program that fetches the game and keeps it up to date |

Rules that hold everywhere:

1. **The web apps never write game tables.** Every table has one service that
   writes it, as today. The panel has tables of its own (staff, log, news) and a
   database user that can write only those. The website has no database access.
2. **A switch works when the panel does not.** Switches are stored in
   PostgreSQL. A command on the server sets them without the panel.
3. **Nothing says "done" before it is.** The panel shows which cores have
   taken over a change.
4. **Nothing a player owns is lost through a switch.** Switches stop things
   from happening; they delete no quest progress and no item.

```
 players ── launcher ──▶ static files (releases)
    │
    └────── website ───▶ login ◀── gateway
                           ▲
                           │ ban, mute
 staff ─VPN─ admin panel ──┼──▶ chat    mute now
                           │
                           └──▶ world ──▶ gateway   close the connection
                                  │
                                  └─────▶ cores     save the character,
                                                    refresh the switches
```

There is no new service. `world` is the one place that knows every player and
every core, so the panel never has to know where somebody is.

## 2. Order of work

| Step | Content | Needs | Size |
|---|---|---|---|
| 1 | Live switches in the core, with a command to set them | - | M |
| 2 | Release basics: the next protocol, content version, address and certificate | - | M |
| 3 | Bans, mutes and live kicks, with a command | 2 | M |
| 4 | Admin panel with staff, roles and log | 1, 3 | L |
| 5 | Launcher and release tool (**built**) | 2 for strangers | L |
| 6 | Website with accounts, e-mail and password reset | 2, for news 4 | L |
| 7 | Tuning of numbers | 4 | M |
| 8 | Reports, giving items back, item history | 4 | M |

Step 1 is first because it is useful at once and needs nothing else. After
step 2, the launcher (5) can be built beside 3 and 4 by somebody else.

**A few friends** need 1, 2 and daily backups. **Strangers** need 1 to 6 and
reports from 8. **On Steam**, step 5 is dropped; the release tool of step 5
still makes what is uploaded.

## 3. Live switches (step 1)

### What can be switched

"Where" is the place in the core that has to ask. All of them exist today.

| Switch | Effect | Where |
|---|---|---|
| **Quest: no new starts** | nobody can begin it; who has it can finish | entries of `crates/story`, see below |
| **Quest: paused** | nothing begins, counts or pays out; progress is kept | see below |
| **Item: not created** | no longer dropped, sold by shops or given by quests | `drop_loot`, `reserve_drop`, `plan_purchase`, stories |
| **Item: frozen** | also not used, equipped, sold or traded | `plan_item`, `plan_sale`, `set_offer`, `try_trade` |
| **Drop: one item of one monster** | that line of the loot table is skipped | `drop_loot` |
| **Monster: no loot, gold or experience** | it can still be killed, and counts for quests | `drop_loot`, `record_kill` |
| **Monster: gone** | does not come back; those there leave without loot | `spawn_monster` |
| **Shop** | an NPC neither buys nor sells | `shop` in `sim/shop.rs` |
| **Portal** | does not carry anybody; a notice says so | `enter_portal` |
| **Skill** | cannot be used | `use_skill` |
| **Trading** | no new trades, open ones are cancelled | `trade_request`, `check_deals` |
| **Chat channel** | global, map, party, guild or whispers | `services/chat` |
| **New accounts / logins** | refused with a message; staff can still log in | `services/login` |
| **Economy stop** | loot, shops and trading at once: the answer to a duplication bug | the ones above |

Not a switch: closing a whole map. Players would have to be moved off it, and
the town is where everybody begins. Stopping its core does nearly the same.

### Pausing a quest

The hardest one. Taking the story out of the data, as `STORY_RELOAD` could,
is not enough: clients read their own story files, all conversations end, and
other stories may refer to it. Instead:

* `story::View` gets `availability(story)`: open, no new starts, or paused.
  Every question about a story already goes through `View`, so marks over
  heads, useful objects, conversations and party offers follow by themselves.
  The sandbox of the editor always answers "open".
* **No new starts** hides the entries that belong to the time before the quest
  (`during: before`). `quest::may_start` is only the last safeguard: a run that
  is refused there ends as an error of the story, in the middle of a sentence.
* `QuestBook::happened` takes no `View`. It has to be told what is paused, or
  kills would go on counting. After the pause, what is to be collected is
  counted again, as on entering the world; kills and visits made meanwhile do
  not count.
* Conversations about the quest end with a notice. Runs that wait
  (`StoryState::later`) stay where they are.
* An exchange that is **already being written finishes**. Holding it back would
  block every other quest of that player, because only one exchange of a
  character runs at a time.
* **Time limits** do not run out during a pause. Afterwards a quest that was
  under way gets the later of its old deadline and "end of the pause + the
  full time limit". That gives the same result however often it is worked
  out, so it also works for players who were offline.
* A quest that hands out an item that is not created or frozen **counts as
  paused**. Otherwise its reward would fail and the player would be sent down
  the wrong branch of the story, the one for a full bag.

Two of the six stories are no quests (the baker's greetings and the merchant's
shop). Pausing the second closes the shop, since the conversation opens it.

### How a switch reaches the game

New tables, written by `world` (by the command itself only while `world` is
down):

```sql
live_switches (kind TEXT, target INTEGER, target2 INTEGER, level TEXT,
               reason TEXT, set_by TEXT, set_at, expires_at)
live_changes  -- append-only: every change with old and new value
```

**Nothing looks at regular intervals. Saving sends a refresh:**

1. The panel or the command calls `world`: `SetSwitch`.
2. `world` checks the change against the data and stores it.
3. `world` sends `RefreshLive` to all cores it knows, and to `login` and `chat`
   if the switch concerns them.
4. Each reads the switches again, applies them and only then answers.
5. The answer to the panel names each one: applied, not reached, or "does not
   know this switch". What was not reached is red, with a button that sends the
   refresh again.

Saving and refreshing are one call, so nobody can forget the second half.

A refresh can be missed, so everyone also reads the switches at these moments:

* **A core at its start**, before it registers with `world`: a restart can never
  bring a switched-off item back. Without the database it waits.
* **A core right after it has registered, and after contact with `world` was
  lost and is back.** A change made in between would be missed otherwise. The
  heartbeat that exists already notices both; it only triggers the reading.
* **`login` and `chat` at their start.** `chat` has no database access and asks
  `world`; until it has an answer, no chat channel counts as switched off.
* **`world` at its start** sends one refresh to `login` and `chat`, for what was
  stored while it was down. The cores read by themselves when they reconnect.

Further:

* **Two refreshes at once:** each service reads one at a time, and a refresh
  that arrives while it reads makes it read once more. An older answer can
  then never replace a newer one.
* **A switch with an end** is sent with that time. Each service lifts it by
  itself, without another refresh.
* **Database gone during a refresh:** the last known switches stay in force and
  the panel shows the core as red.
* A new crate `crates/live` holds the kinds, the checks and the reading.
* The core takes a new set over between two ticks, as it does with stories
  today, but does not touch `GameData`. **Changing `GameData` would not be
  enough:** living monsters and spawners hold their own copy of their
  definition (`Spawner::def`, `Monster::def`). The switches are a list of
  their own that is asked at the moment something happens.
* Drops on the ground of an item that is no longer created are removed, except
  one that is being picked up at that moment.

### The command

```
scripts\mmo.ps1 live list
scripts\mmo.ps1 live off quest wolves_at_the_gate --reason "reward twice"
scripts\mmo.ps1 live off drop alpha_wolf/ruby_ring --reason "drops too often"
scripts\mmo.ps1 live on quest wolves_at_the_gate
```

It takes the text keys of the data files, checks them, requires a reason,
**says what else is affected** ("two quests ask for this item") and waits until
every core has confirmed. It stays as the way in when the panel is down. It
calls `world` as the panel does. If `world` itself is down, it stores the
switch directly and says that it takes effect when `world` is back and the
cores have reconnected.

### Done when

* Every switch has a core test: it stops the thing, and the thing works again
  after it is lifted.
* Pausing a quest in the middle of a conversation, of a stage with a time limit
  and of an exchange loses nothing.
* The audit views (`item_audit_mismatches` and the others) stay empty.
* A core that is restarted with a switch set never creates the item.
* A core that was out of contact while a switch was set has it as soon as it is
  back.

## 4. Release basics (step 2)

**The next protocol, once for everything**, so that players update once:
`KickReason` and `HelloReject` get "suspended" (until when, why) and
"maintenance"; a new `GameEvent` names the closed quests so that the quest
log and the map can show them; a new event carries announcements. `Hello` gets
the content version. The gateway decodes the whole `Hello` before it looks at
the version, so an old client would be told "protocol violation" instead of
"please update". The gateway has to read the version first.

**Content version.** Client and server each read their own copy of `data/`. If
they differ, quests and prices are shown wrongly. A hash over `data/` is
compared at `Hello`; a difference means "please update".

**Address.** The login address is built into released clients. It needs a
domain that you own.

**Certificate.** Today the client trusts one file, `certs/ca.pem`, and the
private key of that authority is thrown away on purpose (decision 8). Compiled
in as it is, **every renewal would need a new client**. Released clients
should trust the ordinary public authorities, with a free certificate for the
domain that renews itself. Development keeps its own. I found no code by
which login and gateway take over a renewed certificate while running; that
has to be added, or they are restarted at a quiet hour.

**Bundle key.** `MMO_BUNDLE_KEY` is set when a release is built and kept in a
password manager, never in the repository.

**Backups.** Today only by hand (`scripts\mmo.ps1 backup`). Daily, before every
migration, with a copy on another machine, and restoring tried out once.

## 5. Bans, mutes and kicks (step 3)

`accounts` gets `banned_until`, `ban_reason` and `muted_until`; "for ever" is
the date `infinity`. `login` owns the table and writes it. A new append-only
table `account_actions` keeps the history: what, why (what the player sees, and
an internal note), until when, by whom.

**A ban, step by step:**

1. The panel calls `login`: `SetBan`. It is stored with its history row.
2. The panel calls `world`: `KickAccount`. `world` looks up the core and the
   gateway of the account, has the character saved and taken out of the world,
   and has the connection closed. Those parts exist: `evict_account` and the
   `Kick` event, used today when somebody logs in a second time.
3. The panel shows both results: "banned, was online, kicked".

In this order, or the player could log straight back in. If the kick fails, the
ban holds and the kick can be repeated. "Kick" without a ban is step 2 alone.

| Where a ban is checked | Why |
|---|---|
| `login`, after the **correct** password | refuses, with reason and end. Not before: otherwise anybody could ask who is banned |
| `login`, redeeming a ticket | the ticket may be older than the ban |
| `world`, `OpenSession`, inside its lock per account | a login at the very moment of the ban. The kick takes the same lock, so one of the two always catches it |

**A mute** is stored by `login`; then the panel tells `chat`, which applies it at
once and tells the player when they write. `chat` asks `login` for the mute
whenever a player comes online, so it survives a restart. If `login` cannot be
reached, the player can write.

Until there is a panel: `scripts\mmo.ps1 ban NAME --days 7 --reason "..."`,
`unban`, `mute`, `kick`.

Bans of network addresses are left out at first: they hit households and
mobile networks, and are easy to get around.

### Secrets

Today one `INTERNAL_SECRET` opens every internal call. The website must not
have it: whoever broke into the website would control the game. The website
and the panel each get a secret of their own, accepted only for the calls that
they need. The panel calls from its server side only; the secret never reaches
a browser.

## 6. Admin panel (step 4)

### Staff

* Staff accounts are **separate from player accounts**.
* Sign-in with a passkey, and a second one as a spare. No passwords. The first
  owner is created by a command on the server.
* **The panel decides who may do what**, on its server, in one place through
  which every call to the game goes (a data access layer). It writes
  `staff_log` (append-only) before the call, and the result after it, so that a
  call that breaks off is in the log as well.
* The name of the staff member goes along with each call and is stored with bans
  and switches.
* The price of having no service in between: whoever takes over the panel can do
  everything the panel can. That is acceptable behind a VPN with a few people. If
  there are many moderators one day, rights and log can move into a service of
  their own; the calls to the game stay the same.

| Role | May |
|---|---|
| Viewer | look at everything but internal notes |
| Moderator | warn, mute, kick, suspend for up to 7 days |
| Operator | also ban, set switches and announcements, change numbers |
| Owner | also manage staff and give items back |

### Pages

| Page | Content |
|---|---|
| **Overview** | players online per map, tick times of the cores, active switches, services that do not answer |
| **Emergency** | the switches, with search; most used at the top |
| **Players** | search by account or character; online or not, map and core; bans and mutes, characters, quests |
| **Character** | bag, gold, and the history of both from the audit tables |
| **Numbers** | step 7 |
| **Announcements** | message in the game, news on the website, maintenance |
| **Log** | who did what, when and why |
| **Staff** | roles, sessions, passkeys |

How the emergency page works: choose what, see **what else it affects**, write
a reason, confirm. Then it shows for each core whether it has applied it. A red
bar on every page lists what is switched off and since when, so that nothing is
forgotten.
Setting a switch takes one confirmation, "economy stop" requires typing a word.

What the panel shows of the game, it asks the services for: `world` for players,
cores, switches and the names of items, monsters and quests (it reads `data/`
already), `login` for accounts. For bags and histories its database user may
read the tables, not write them.

The panel is **not reachable from the internet**: a VPN such as Tailscale or
WireGuard, or an SSH tunnel. The passkey comes on top of that.

## 7. Website (step 6)

Pages: start, news, download, server status, register, sign in, my account,
password reset, support and appeals, imprint, privacy, rules. What the law
requires on them depends on the country; have that looked at before
strangers can register.

**Accounts stay with `login`**, which keeps the only copy of the password
rules and hashes:

* New internal calls: register, sign in, sign out, change password, confirm
  e-mail, reset, list characters.
* They carry the address of the visitor. Otherwise all visitors would share
  one limit, that of the website itself.
* News and server status come through `login` too, which reads the news that the
  panel writes. The launcher gets them there as well.
* A web session is a random token in an `HttpOnly` cookie; only its hash is
  stored, as with tickets.
* **E-mail** is new: accounts have only a name and a password today. It stays
  optional, and whoever has none cannot reset their password. Asking for a
  reset always gives the same answer, whether or not the address exists.
* A changed or reset password ends all sessions, on the web and in the game.
* An e-mail provider is needed for sending.
* Registering in the game stays possible, with the same limits.

Later: ranking, guild pages, profiles, only for players who agree to it.

## 8. Web stack

```
web/
  apps/site       public
  apps/admin      private
  packages/ui     shared components
  packages/api    typed calls to the services, made from proto/
```

* **Next.js 16** with the App Router, React and TypeScript in strict mode,
  `pnpm` workspace. Next.js needs Node.js 20.9 or later; take the current LTS.
  Fix the exact versions when work begins.
* **Two apps, not one with a hidden area:** a hole in the public site then
  does not lead to the panel. Each is its own container.
* **Where rights are checked:** the Next.js guide says that Proxy (formerly
  middleware) must not be the only protection, and that every Server Action is
  an entry point of its own. Real case: CVE-2025-29927 let requests pass
  middleware checks entirely. On the website `login` decides
  each time. In the panel the data access layer does, for every single action.
* Security updates of Next.js are applied within days.
* A reverse proxy (Caddy) in front of the site renews its certificate.
* Tests: Vitest for the parts, Playwright for registering, reset, ban, switch.
  They get a command of their own, `scripts\mmo.ps1 check-web`.

## 9. Launcher and releases (step 5)

**Built.** [launcher/README.md](../../launcher/README.md) says how it works. It
differs from what was planned here in one thing: the server holds no whole
bundles, only packs with the pieces that are new in each release. That keeps
uploads as small as downloads, and lets the program be compressed.

[deploy/README.md](../../deploy/README.md) says how a server for a few friends
is set up, updated and backed up. It uses a certificate of our own that does
not run out; the public one for login and gateway (step 2) is still open, as are
signing the programs for Windows, announcing maintenance before
publishing.

### Windows warnings

New programs show a SmartScreen warning until they have a reputation, **also
when they are signed**; since 2024 the expensive EV certificates no longer
change that. Signing with the same identity every time lets a reputation grow.
Azure Artifact Signing costs about 10 dollars a month. As an individual one
can use it only in the USA and Canada, as an organisation also in the EU and
the UK; others need an ordinary (OV) certificate. For a few friends, unsigned
with a word of explanation is enough.

## 10. Tuning numbers (step 7)

The question is not what the server could change, but **what the client also
reads from its own files**. That was looked up in `client/src`:

| Group | Values | Live? |
|---|---|---|
| **Only the server uses them** | drop chances, gold and experience of monsters, their health, attack and return time, the party bonus | **yes** |
| **The client shows them** | prices, what shops sell, the selling ratio, cooldowns, mana costs, item values, ranges | only when the server sends them; until then with a release |
| **The client calculates with them** | walking speed, size of the player, collision, length of the day | **never live**: players would jump back while walking |
| **Would change what players have** | experience per level | **never live**: the level is worked out from all experience, so everybody's level would shift |

For the first group:

* `live_values` beside `live_switches`, stored and refreshed the same way. Changes apply to the
  next kill or the next monster that appears.
* Limits in the code, for example a drop chance from 0 to 1 and experience at
  most three times the normal value. Beyond them `world` refuses.
* Old value, new value and the effect side by side before confirming: "about 1
  in 5 → 1 in 20".
* An optional end, for a weekend with double experience.
* **The files stay the truth.** What stays changed for good is taken into
  `data/`. The panel lists every difference and writes out the lines to change.
  Otherwise nobody knows after three months what the game's numbers are.

Changing quests themselves (texts, rewards, steps) stays with the editor and a
release. In an emergency: pause it live, repair it, release it, open it again.

## 11. Reports and giving items back (step 8)

* **Reports** from the game: choose a player and a reason. Chat is not stored
  today. When a report is sent, the last messages of that channel are kept with
  it, for a limited time that the privacy page names.
* **Giving an item back** without breaking the item rules: `world` stores a
  grant and tells the core. The core that owns the character carries it out in one
  transaction, now or when the player next enters. The number of the grant is
  the number of the operation and `minted_from`, so it can never be paid out
  twice. The reason in the audit is `staff_grant`.
* **Taking away** duplicated items goes the same way, and needs the owner role.
* The **history of an item** from `item_audit`: who had it, when, from where.

The panel never writes into `items` or `characters.gold` itself: a core that has
the character loaded would not know about it.

## 12. Open decisions

| Decision | Suggestion | Needed for |
|---|---|---|
| Own launcher or Steam | friends: a ZIP; decide after that | 5 |
| Domain | yours to choose | 2 |
| Where the server stands | one rented Linux server with Docker | 2 |
| E-mail provider | choose when step 6 begins | 6 |
| E-mail required? | optional | 6 |
| Access to the panel | Tailscale | 4 |
| Who becomes staff | you as the only owner at first | 4 |

## 13. Risks

* **Pausing quests** goes into the most delicate part of the core, where
  rewards must be given exactly once. That is why it comes first, with tests of
  its own and before anybody plays.
* **`mmo.ps1 check-full`** has no recorded run since the large changes of 26 and
  27 December. It should run once before the first outsider plays.
* **The web apps bring a second world** (Node.js and its packages) with its own
  security updates. That is lasting work, not only building.
* **One server** means that everything stands still when it does. Fine for the
  beginning; backups on another machine are then all the more important.

## Sources

* [Next.js: authentication](https://nextjs.org/docs/app/guides/authentication),
  [installation](https://nextjs.org/docs/app/getting-started/installation)
* [CVE-2025-29927](https://nvd.nist.gov/vuln/detail/CVE-2025-29927)
* [Microsoft: code signing options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options)
* How others do it: [World of Warcraft hotfixes, August 2024](https://news.blizzard.com/en-us/article/24122901/hotfixes-august-23-2024),
  where weekly quests were switched off on the running servers
