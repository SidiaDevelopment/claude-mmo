//! `bots check malformed`: whatever a client sends, only its own connection
//! suffers. Two ordinary bots play all the time and must not notice.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use netclient::{LoginClient, LoginError};
use protocol::{
    encode_frame, ActionKind, ChatChannel, ClientDatagram, ClientMsg, EntityId, FrameReader,
    GameEvent, GameRequest, HelloReject, ItemId, ItemRequest, KickReason, MoveInput, MoveInputs,
    ServerMsg, ShopError, ShopRequest, SkillId, SocialRequest, TradeError, TradeRequest, Vec3,
    WorldError, MAX_CLIENT_FRAME, MAX_SOCIAL_FRAME, TICK_DT,
};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use tokio::io::AsyncWriteExt;
use tokio::task::JoinSet;
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{Account, Bot, FRAME};
use crate::crew::Crew;
use crate::docker::SERVICES;
use crate::fighter::Style;
use crate::hostile::{ended, hello, Door, End, Raw};
use crate::{pair, playthrough};

const FUZZ_BEFORE_HELLO: usize = 200;
const FUZZ_ACCOUNTS: usize = 6;
const FUZZ_PER_ACCOUNT: usize = 8;
const CONNECTIONS: usize = 500;
/// The gateway waits 5 s for `Hello`.
const HELLO_LIMIT: Duration = Duration::from_secs(9);
const NO_HELLO: u64 = 2;

pub async fn run(backend: &'static Backend, seed: Option<u64>) -> Result<String> {
    let docker = &backend.docker;
    docker.ensure_ready_to_break().await?;
    let seed = seed.unwrap_or_else(rand::random);
    println!("random input from seed {seed}");
    let mut rng = StdRng::seed_from_u64(seed);
    let before = docker.runs(&SERVICES).await?;
    let mut crew = Crew::assemble(backend, 2, Style::default()).await?;

    // Any ticket tells where the gateway is.
    let guest = Account::register(backend).await?;
    let door = Door::new(backend, &guest.ticket(backend).await?.gateway_addr).await?;

    let before_hello = fuzz_before_hello(&door, &mut rng)
        .await
        .context("garbage before Hello")?;
    calm(&mut crew).await?;
    hellos(backend, &door)
        .await
        .context("wrong Hello messages")?;
    let after_hello = fuzz_after_hello(backend, &door, &mut rng)
        .await
        .context("garbage after Hello")?;
    calm(&mut crew).await?;
    let hostile_social = hostile_social(backend, &door, &mut rng)
        .await
        .context("garbage on the social stream")?;
    calm(&mut crew).await?;
    let absurd = absurd_requests(backend).await.context("absurd requests")?;
    let applied = absurd_movement(backend, &door, &mut rng)
        .await
        .context("absurd movement")?;
    calm(&mut crew).await?;
    floods(backend, &door).await.context("floods")?;
    calm(&mut crew).await?;
    crowd(backend, &door).await.context("many connections")?;
    calm(&mut crew).await?;
    outside_protocols(backend, &door, &mut rng)
        .await
        .context("garbage on the ports")?;

    tokio::time::sleep(Duration::from_secs(1)).await;
    let silence = calm(&mut crew).await?;
    let logs = crew.logs();
    let updates = logs
        .iter()
        .map(|l| l.counters.move_updates)
        .min()
        .unwrap_or(0);
    let walked: f32 = logs.iter().map(|l| l.walked).sum();
    ensure!(
        walked > 10.0,
        "the ordinary bots hardly moved, so nothing was shown"
    );
    println!(
        "meanwhile {} ordinary bots walked {walked:.0} m, got at least {updates} updates each, longest pause {} ms",
        logs.len(),
        silence.as_millis()
    );
    for bot in crew.dismiss().await? {
        bot.disconnect().await;
    }
    docker.ensure_undisturbed(&before).await?;
    println!(
        "all {} containers healthy, none restarted, no panic in their logs",
        SERVICES.len()
    );
    Ok(format!(
        "{} hostile streams, {absurd} absurd requests answered, {applied} absurd movements applied safely, \
         {CONNECTIONS} connections at once; longest pause of a normal bot {} ms (seed {seed})",
        before_hello + after_hello + hostile_social,
        silence.as_millis()
    ))
}

async fn calm(crew: &mut Crew) -> Result<Duration> {
    crew.ensure_alive().await?;
    crew.ensure_undisturbed(0, Duration::from_secs(1))
        .context("an ordinary bot noticed the attack")
}

// ------------------------------------------------------------------ frames

/// Something to write to the gameplay stream.
#[derive(Debug, Clone)]
struct Garbage {
    kind: &'static str,
    bytes: Vec<u8>,
    /// End the stream afterwards.
    finish: bool,
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
    bytes.extend_from_slice(body);
    bytes
}

fn random_bytes(rng: &mut StdRng, max: usize) -> Vec<u8> {
    let len = rng.random_range(1..=max);
    (0..len).map(|_| rng.random()).collect()
}

fn sample_messages() -> Vec<ClientMsg> {
    let (id, entity) = (Uuid::from_u128(7), EntityId(3));
    vec![
        hello("a ticket that does not exist"),
        ClientMsg::ListCharacters,
        ClientMsg::CreateCharacter {
            name: "Somebody".into(),
        },
        ClientMsg::EnterWorld { character_id: id },
        ClientMsg::Ping { nonce: 5 },
        ClientMsg::LeaveWorld,
        ClientMsg::Game(GameRequest::Logout),
        ClientMsg::Game(GameRequest::CancelLogout),
        ClientMsg::Game(GameRequest::StartAttack { target: entity }),
        ClientMsg::Game(GameRequest::UseSkill {
            skill: SkillId(1),
            target: Some(entity),
        }),
        ClientMsg::Game(GameRequest::PickUp { drop: entity }),
        ClientMsg::Game(GameRequest::Item {
            req: 1,
            op: ItemRequest::MoveInBag {
                item: id,
                to_slot: 4,
            },
        }),
        ClientMsg::Game(GameRequest::Shop {
            req: 2,
            op: ShopRequest::Buy {
                npc: entity,
                item: ItemId(11),
                quantity: 3,
            },
        }),
        ClientMsg::Game(GameRequest::Trade(TradeRequest::SetOffer {
            items: vec![id, id],
            gold: 9,
        })),
    ]
}

fn garbage(rng: &mut StdRng) -> Garbage {
    let samples = sample_messages();
    let body = protocol::encode(&samples[rng.random_range(0..samples.len())]).unwrap_or_default();
    let (kind, bytes, finish) = match rng.random_range(0..6) {
        0 => (
            "random bytes in a frame",
            frame(&random_bytes(rng, 300)),
            false,
        ),
        1 => (
            "random bytes without a frame",
            random_bytes(rng, 5000),
            true,
        ),
        2 => {
            let whole = frame(&body);
            let cut = rng.random_range(1..whole.len());
            ("a frame cut off", whole[..cut].to_vec(), true)
        }
        3 => {
            let len = rng.random_range(MAX_CLIENT_FRAME as u32 + 1..=u32::MAX);
            (
                "an oversized frame",
                [&len.to_le_bytes()[..], &random_bytes(rng, 3000)].concat(),
                false,
            )
        }
        4 => {
            let mut flipped = body;
            for _ in 0..rng.random_range(1..=3) {
                let at = rng.random_range(0..flipped.len());
                flipped[at] ^= 1 << rng.random_range(0..8);
            }
            ("a message with flipped bits", frame(&flipped), false)
        }
        _ => {
            let extra = random_bytes(rng, 10);
            (
                "a message with extra bytes",
                frame(&[body, extra].concat()),
                false,
            )
        }
    };
    Garbage {
        kind,
        bytes,
        finish,
    }
}

/// Whether the protocol obliges the gateway to end a connection that has
/// already said Hello.
fn breaks_protocol(garbage: &Garbage) -> bool {
    let mut frames = FrameReader::new(MAX_CLIENT_FRAME);
    frames.push(&garbage.bytes);
    loop {
        match frames.next_frame() {
            Err(_) => return true,
            Ok(None) => return garbage.finish && frames.buffered() > 0,
            Ok(Some(body)) => match protocol::decode::<ClientMsg>(&body) {
                Err(_) | Ok(ClientMsg::Hello { .. }) => return true,
                Ok(_) => {}
            },
        }
    }
}

async fn fuzz_before_hello(door: &Door, rng: &mut StdRng) -> Result<usize> {
    let (mut kicked, mut rejected, mut hung_up) = (0, 0, 0);
    let mut running: JoinSet<Result<(Garbage, End)>> = JoinSet::new();
    let mut todo: Vec<Garbage> = (0..FUZZ_BEFORE_HELLO).map(|_| garbage(rng)).collect();
    // Valid messages, but not Hello.
    let too_early = sample_messages().into_iter().skip(1);
    for msg in too_early {
        todo.push(Garbage {
            kind: "a message before Hello",
            bytes: encode_frame(&msg)?,
            finish: false,
        });
    }
    let total = todo.len();
    while !todo.is_empty() || !running.is_empty() {
        if running.len() < 16 {
            if let Some(garbage) = todo.pop() {
                let mut raw = door.knock().await?;
                running.spawn(async move {
                    raw.write(&garbage.bytes).await;
                    if garbage.finish {
                        raw.finish();
                    }
                    Ok((garbage, raw.end(HELLO_LIMIT).await))
                });
                continue;
            }
        }
        let Some(done) = running.join_next().await else {
            break;
        };
        let (garbage, end) = done.context("a hostile client crashed")??;
        match end {
            End::Kicked(KickReason::ProtocolViolation) => kicked += 1,
            // The rejection itself is a message; a wrong Hello may be valid.
            End::Closed(1) => rejected += 1,
            End::Closed(_) => hung_up += 1,
            End::Kicked(_) | End::Lost(_) | End::StillOpen => {
                bail!(
                    "{} before Hello ended with {end:?}: {:02x?}",
                    garbage.kind,
                    head(&garbage.bytes)
                )
            }
        }
    }
    println!(
        "{total} connections with garbage instead of Hello: {kicked} kicked for ProtocolViolation, \
         {rejected} refused, {hung_up} closed for lack of a Hello"
    );
    ensure!(
        kicked > total / 2,
        "only {kicked} of {total} were recognised as protocol violations"
    );
    Ok(total)
}

fn head(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.len().min(64)]
}

async fn hellos(backend: &'static Backend, door: &Door) -> Result<()> {
    let mut cases = Vec::new();
    for protocol_version in [0, protocol::PROTOCOL_VERSION + 1, u16::MAX] {
        // Even with a good ticket.
        let ticket = Account::register(backend)
            .await?
            .ticket(backend)
            .await?
            .ticket;
        let expected = HelloReject::VersionMismatch {
            server_version: protocol::PROTOCOL_VERSION,
        };
        cases.push((
            ClientMsg::Hello {
                protocol_version,
                ticket,
            },
            expected,
        ));
    }
    for ticket in [
        "",
        "x",
        "'; DROP TABLE accounts; --",
        "\0\u{1F600}",
        &"A".repeat(43),
        &"A".repeat(1900),
    ] {
        cases.push((hello(ticket), HelloReject::BadTicket));
    }
    let count = cases.len();
    for (msg, expected) in cases {
        let mut raw = door.knock().await?;
        raw.msg(&msg).await?;
        let reason = raw
            .wait(Duration::from_secs(5), |msg| match msg {
                ServerMsg::HelloRejected { reason } => Some(reason.clone()),
                _ => None,
            })
            .await?;
        ensure!(reason == expected, "expected {expected:?}, got {reason:?}");
        let end = raw.end(Duration::from_secs(5)).await;
        ensure!(
            matches!(end, End::Closed(_)),
            "a refused connection ended with {end:?}"
        );
    }
    println!("{count} Hellos with a wrong version or ticket: each refused with the right reason");
    Ok(())
}

async fn fuzz_after_hello(
    backend: &'static Backend,
    door: &Door,
    rng: &mut StdRng,
) -> Result<usize> {
    let mut kicked = 0;
    let mut survived = 0;
    let mut kinds = std::collections::BTreeMap::<&str, usize>::new();
    for _ in 0..FUZZ_ACCOUNTS {
        let mut bot = Bot::join(backend).await?;
        let character_id = bot.create_character().await?.id;
        let account = bot.account.clone();
        bot.disconnect().await;
        for number in 0..FUZZ_PER_ACCOUNT {
            let mut raw = door.enter(&account.ticket(backend).await?.ticket).await?;
            // Half of them attack from inside the world.
            if number % 2 == 0 {
                raw.msg(&ClientMsg::EnterWorld { character_id }).await?;
                raw.wait(Duration::from_secs(10), |m| {
                    matches!(m, ServerMsg::EnteredWorld(_)).then_some(())
                })
                .await?;
            }
            // Until the server has to object, or a few times.
            for attempt in 0..10 {
                let garbage = if number == 1 && attempt == 0 {
                    Garbage {
                        kind: "a second Hello",
                        bytes: encode_frame(&hello("x"))?,
                        finish: false,
                    }
                } else {
                    garbage(rng)
                };
                let must_end = breaks_protocol(&garbage);
                *kinds.entry(garbage.kind).or_default() += 1;
                raw.write(&garbage.bytes).await;
                if garbage.finish {
                    raw.finish();
                }
                if must_end {
                    let end = raw.end(Duration::from_secs(10)).await;
                    ensure!(
                        end == End::Kicked(KickReason::ProtocolViolation),
                        "{} ended with {end:?}: {:02x?}",
                        garbage.kind,
                        head(&garbage.bytes)
                    );
                    kicked += 1;
                    break;
                }
                if garbage.finish {
                    break; // Complete messages and a proper goodbye.
                }
                ensure!(
                    raw.is_alive().await,
                    "a harmless message ended the session: {:02x?}",
                    head(&garbage.bytes)
                );
                survived += 1;
            }
        }
    }
    println!(
        "{} sessions with garbage after Hello: {kicked} kicked for ProtocolViolation, {survived} pieces were \
         valid by chance and harmless ({kinds:?})",
        FUZZ_ACCOUNTS * FUZZ_PER_ACCOUNT
    );
    Ok(kicked + survived)
}

// ---------------------------------------------------------------- requests

/// Valid messages with absurd contents, or in the wrong state. Returns how
/// many requests to the core were answered.
async fn absurd_requests(backend: &'static Backend) -> Result<usize> {
    let mut victim = Bot::newcomer(backend).await?;
    let mut bot = Bot::join(backend).await?;

    // At character selection.
    let mut refusals = 0;
    let mut expect = |what: &str, got: Result<()>, expected: WorldError| {
        refusals += 1;
        match got {
            Err(e)
                if e.downcast_ref()
                    == Some(&crate::bot::Interruption::Refused(expected.clone())) =>
            {
                Ok(())
            }
            other => bail!("{what}: expected {expected:?}, got {other:?}"),
        }
    };
    for name in [
        "",
        "ab",
        "1abc",
        "has space",
        "'; DROP TABLE characters; --",
        "\u{202e}\u{1F600}abc",
        &"a".repeat(1500),
    ] {
        let got = bot.create_named(name).await.map(drop);
        expect(
            &format!("a character named {:.20?}", name),
            got,
            WorldError::InvalidName,
        )?;
    }
    let got = bot
        .create_named(&victim.name.to_uppercase())
        .await
        .map(drop);
    expect("a taken name", got, WorldError::NameTaken)?;
    for (what, id) in [
        ("no character", Uuid::nil()),
        ("another player's character", victim.character_id()?),
    ] {
        let got = bot.enter_as(id).await;
        expect(what, got, WorldError::NoSuchCharacter)?;
    }
    bot.send(&ClientMsg::LeaveWorld)?;
    let got = bot
        .answer("leaving from the selection", |msg| {
            matches!(msg, ServerMsg::LeftWorld { .. }).then_some(())
        })
        .await;
    expect("leaving from the selection", got, WorldError::NotInWorld)?;
    bot.send(&ClientMsg::Game(GameRequest::Respawn))?;
    bot.ping().await?;
    let id = bot.create_character().await?.id;
    bot.enter_world().await?;
    let got = bot.enter_as(id).await;
    expect("entering twice", got, WorldError::AlreadyInWorld)?;
    println!(
        "{refusals} absurd or misplaced requests to world: each refused with the right reason"
    );

    let answered = if backend.movement_only {
        0
    } else {
        absurd_game_requests(&mut bot, &mut victim, backend).await?
            + absurd_deals(&mut bot, &mut victim, backend).await?
    };
    bot.walk([0.0, 1.0], 5)
        .await
        .context("the bot after its absurd requests")?;
    bot.disconnect().await;
    victim.disconnect().await;
    Ok(answered)
}

async fn absurd_game_requests(
    bot: &mut Bot,
    victim: &mut Bot,
    backend: &'static Backend,
) -> Result<usize> {
    let me = bot.me()?.id;
    let other = victim.me()?.id;
    let nobody = EntityId(u32::MAX);
    let mut requests: Vec<GameRequest> = Vec::new();
    for target in [EntityId(0), nobody, me, other] {
        requests.push(GameRequest::StartAttack { target });
        requests.push(GameRequest::UseSkill {
            skill: backend.skill_id("power_strike")?,
            target: Some(target),
        });
        requests.push(GameRequest::PickUp { drop: target });
    }
    for number in [0, 5, 255, 60_000, u16::MAX] {
        requests.push(GameRequest::UseSkill {
            skill: SkillId(number),
            target: Some(nobody),
        });
    }
    requests.push(GameRequest::UseSkill {
        skill: backend.skill_id("fire_bolt")?,
        target: None,
    });
    requests.push(GameRequest::Respawn);
    // Somebody else's real item, if there is one in the database.
    let stolen: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM items WHERE owner_character_id <> $1 LIMIT 1")
            .bind(bot.character_id()?)
            .fetch_optional(&backend.database()?)
            .await?;
    let items = [Some(Uuid::nil()), Some(Uuid::max()), stolen];
    let mut req = 0;
    for item in items.into_iter().flatten() {
        for op in [
            ItemRequest::MoveInBag { item, to_slot: 0 },
            ItemRequest::MoveInBag {
                item,
                to_slot: u16::MAX,
            },
            ItemRequest::Equip { item },
            ItemRequest::Unequip { item },
            ItemRequest::Destroy { item },
            ItemRequest::Use { item },
        ] {
            req += 1;
            requests.push(GameRequest::Item { req, op });
        }
    }
    let mut refused = 0;
    for request in &requests {
        bot.send(&ClientMsg::Game(request.clone()))?;
        let expected = request.clone();
        // One at a time, so every answer belongs to its request.
        bot.answer(
            &format!("a refusal of {:.60}", format!("{request:?}")),
            move |msg| match (msg, &expected) {
                (
                    ServerMsg::Game(GameEvent::ItemResult {
                        req,
                        result: Err(_),
                    }),
                    GameRequest::Item { req: r, .. },
                ) if req == r => Some(()),
                (ServerMsg::Game(GameEvent::ActionRejected { action, .. }), request) => {
                    (*action == kind_of(request)?).then_some(())
                }
                _ => None,
            },
        )
        .await?;
        refused += 1;
        bot.idle(FRAME).await?;
    }
    ensure!(
        bot.belongings.items.is_empty(),
        "absurd requests gave the bot items"
    );
    println!(
        "{refused} absurd requests reached the core and were refused{}",
        if stolen.is_some() {
            ", six of them for another player's item"
        } else {
            ""
        }
    );
    Ok(refused)
}

/// Shop and trade requests nobody should be able to make. Each must be
/// refused for the right reason and change nothing.
async fn absurd_deals(bot: &mut Bot, victim: &mut Bot, backend: &'static Backend) -> Result<usize> {
    let pool = backend.database()?;
    let before = audit::holdings(&pool, [bot.character_id()?, victim.character_id()?]).await?;
    let me = bot.me()?.id;
    let nobody = EntityId(u32::MAX);
    let stolen: Uuid =
        sqlx::query_scalar("SELECT id FROM items WHERE owner_character_id <> $1 LIMIT 1")
            .bind(bot.character_id()?)
            .fetch_optional(&pool)
            .await?
            .unwrap_or_else(Uuid::new_v4);
    let merchant = playthrough::go_to_merchant(bot).await?;
    let item = |key| backend.item_id(key);
    let (potion, ring) = (item("health_potion")?, item("copper_ring")?);
    let not_sold = item("wolf_fang_blade")?;
    let buy = |npc, item, quantity| ShopRequest::Buy {
        npc,
        item,
        quantity,
    };
    let sell = |item, quantity| ShopRequest::Sell {
        npc: merchant,
        item,
        quantity,
    };
    let deals = [
        (buy(nobody, potion, 1), ShopError::InvalidNpc),
        (buy(me, potion, 1), ShopError::InvalidNpc),
        (buy(merchant, not_sold, 1), ShopError::NotSold),
        (buy(merchant, ItemId(0), 1), ShopError::NotSold),
        (buy(merchant, ItemId(u16::MAX), 1), ShopError::NotSold),
        (buy(merchant, potion, 0), ShopError::InvalidQuantity),
        (buy(merchant, potion, 100), ShopError::InvalidQuantity),
        (buy(merchant, potion, u16::MAX), ShopError::InvalidQuantity),
        (buy(merchant, ring, 99), ShopError::NotEnoughGold),
        (buy(merchant, potion, 1), ShopError::NotEnoughGold),
        (sell(Uuid::nil(), 1), ShopError::InvalidItem),
        (sell(stolen, 1), ShopError::InvalidItem),
        (sell(stolen, 0), ShopError::InvalidItem),
        (sell(stolen, u16::MAX), ShopError::InvalidItem),
    ];
    let mut refused = 0;
    for (op, expected) in deals {
        let what = format!("{:.80}", format!("{op:?}"));
        let req = bot.shop_request(op)?;
        let got = bot
            .wait_until(&what, |view| view.shop_results.get(&req).copied())
            .await?;
        ensure!(
            got == Err(expected),
            "{what}: expected {expected:?}, got {got:?}"
        );
        refused += 1;
        bot.idle(FRAME * 2).await?;
    }

    // Without a trade.
    for (op, expected) in [
        (
            TradeRequest::Invite { target: me },
            TradeError::InvalidTarget,
        ),
        (
            TradeRequest::Invite { target: nobody },
            TradeError::InvalidTarget,
        ),
        (
            TradeRequest::Invite { target: merchant },
            TradeError::InvalidTarget,
        ),
        (
            TradeRequest::Accept { from: nobody },
            TradeError::WrongState,
        ),
        (TradeRequest::Decline { from: me }, TradeError::WrongState),
        (
            TradeRequest::SetOffer {
                items: vec![],
                gold: 0,
            },
            TradeError::WrongState,
        ),
        (
            TradeRequest::Confirm { version: u32::MAX },
            TradeError::WrongState,
        ),
        (TradeRequest::Cancel, TradeError::WrongState),
    ] {
        refuse_trade(bot, op, expected).await?;
        refused += 1;
    }
    pair::open(victim, bot).await?;
    let offer = |items: Vec<Uuid>, gold| TradeRequest::SetOffer { items, gold };
    for (op, expected) in [
        (offer(vec![], 1), TradeError::NotEnoughGold),
        (offer(vec![], u64::MAX), TradeError::NotEnoughGold),
        (offer(vec![Uuid::nil()], 0), TradeError::InvalidItem),
        (offer(vec![stolen], 0), TradeError::InvalidItem),
        (offer(vec![stolen; 100], 0), TradeError::InvalidItem),
        (
            TradeRequest::Confirm { version: 0 },
            TradeError::StaleVersion,
        ),
        (
            TradeRequest::Confirm { version: u32::MAX },
            TradeError::StaleVersion,
        ),
        (
            TradeRequest::Accept { from: nobody },
            TradeError::WrongState,
        ),
    ] {
        refuse_trade(bot, op, expected).await?;
        refused += 1;
    }
    let trade = pair::state(bot)?;
    ensure!(
        Some(trade.version) == bot.view.trading.first_version
            && !trade.my_confirmed
            && trade.mine.items.is_empty(),
        "refused requests changed the trade: {trade:?}"
    );
    bot.trade_request(TradeRequest::Cancel)?;
    pair::closed(bot, 0).await?;
    pair::closed(victim, 0).await?;
    let after = audit::holdings(&pool, [bot.character_id()?, victim.character_id()?]).await?;
    for (before, after) in before.iter().zip(&after) {
        ensure!(
            before.items == after.items && before.gold == after.gold,
            "absurd deals changed {before:?} to {after:?}"
        );
    }
    println!("{refused} absurd shop and trade requests: each refused with the right reason, nothing changed");
    Ok(refused)
}

async fn refuse_trade(bot: &mut Bot, op: TradeRequest, expected: TradeError) -> Result<()> {
    let what = format!("{:.80}", format!("{op:?}"));
    let seen = bot.view.trading.refused.len();
    bot.trade_request(op)?;
    let got = bot
        .wait_until(&what, |view| view.trading.refused.get(seen).copied())
        .await?;
    ensure!(
        got == expected,
        "{what}: expected {expected:?}, got {got:?}"
    );
    bot.idle(FRAME * 2).await
}

/// Garbage and floods on the social stream. Returns how many streams.
async fn hostile_social(backend: &'static Backend, door: &Door, rng: &mut StdRng) -> Result<usize> {
    let long = SocialRequest::Chat {
        channel: ChatChannel::Global,
        text: "x".repeat(MAX_SOCIAL_FRAME),
    };
    let refresh = encode_frame(&SocialRequest::Refresh)?;
    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        ("a frame over the limit", encode_frame(&long)?),
        ("an endless frame", u32::MAX.to_le_bytes().to_vec()),
        ("an empty frame", frame(&[])),
        ("an unknown request", frame(&[0xff, 0xff])),
        (
            "garbage after a good request",
            [refresh.clone(), frame(&[0xfe])].concat(),
        ),
        (
            "a request with extra bytes",
            frame(&[&protocol::encode(&SocialRequest::Refresh)?[..], &[1, 2, 3]].concat()),
        ),
    ];
    for _ in 0..10 {
        // The first byte is no known request, so chance cannot make it valid.
        let body = [&[0xf0][..], &random_bytes(rng, 200)].concat();
        cases.push(("random bytes", frame(&body)));
    }
    let total = cases.len() + 1;
    let (mut raw, account) = intruder(backend, door).await?;
    for (what, bytes) in cases {
        let _stream = raw.on_social_stream(&bytes).await?;
        let end = raw.end(Duration::from_secs(5)).await;
        ensure!(
            end == End::Kicked(KickReason::ProtocolViolation),
            "{what} on the social stream ended with {end:?}: {:02x?}",
            head(&bytes)
        );
        raw = door.enter(&account.ticket(backend).await?.ticket).await?;
    }
    // Not even malformed, only far too many.
    let start = Instant::now();
    let mut stream = raw.on_social_stream(&refresh).await?;
    while raw.conn.close_reason().is_none() && start.elapsed() < Duration::from_secs(20) {
        if stream.write_all(&refresh.repeat(20)).await.is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let end = raw.end(Duration::from_secs(5)).await;
    ensure!(
        end == End::Kicked(KickReason::RateLimited),
        "a flood of social requests ended with {end:?}"
    );
    println!(
        "{} malformed social streams kicked for ProtocolViolation, a flood for RateLimited after {} ms",
        total - 1,
        start.elapsed().as_millis()
    );
    Ok(total)
}

fn kind_of(request: &GameRequest) -> Option<ActionKind> {
    match request {
        GameRequest::StartAttack { .. } => Some(ActionKind::StartAttack),
        GameRequest::UseSkill { .. } => Some(ActionKind::UseSkill),
        GameRequest::PickUp { .. } => Some(ActionKind::PickUp),
        GameRequest::Respawn => Some(ActionKind::Respawn),
        GameRequest::StopAttack
        | GameRequest::Item { .. }
        | GameRequest::Shop { .. }
        | GameRequest::Trade(_)
        | GameRequest::Logout
        | GameRequest::CancelLogout
        | GameRequest::Talk { .. }
        | GameRequest::TalkContinue
        | GameRequest::TalkChoose { .. }
        | GameRequest::TalkLeave
        | GameRequest::Use { .. }
        | GameRequest::AnswerQuest { .. } => None,
    }
}

// ---------------------------------------------------------------- movement

/// A hostile client in the world.
async fn intruder(backend: &'static Backend, door: &Door) -> Result<(Raw, Account)> {
    let mut bot = Bot::join(backend).await?;
    let character_id = bot.create_character().await?.id;
    let account = bot.account.clone();
    bot.disconnect().await;
    let mut raw = door.enter(&account.ticket(backend).await?.ticket).await?;
    raw.msg(&ClientMsg::EnterWorld { character_id }).await?;
    raw.wait(Duration::from_secs(10), |m| {
        matches!(m, ServerMsg::EnteredWorld(_)).then_some(())
    })
    .await?;
    Ok((raw, account))
}

fn state(raw: &Raw) -> Result<(u32, Vec3)> {
    let me = raw.view.me.as_ref().context("not in the world any more")?;
    ensure!(
        me.position.is_finite(),
        "the server sent the position {:?}",
        me.position
    );
    Ok((me.acked_seq, me.position))
}

/// Returns how many absurd inputs the core has applied.
async fn absurd_movement(backend: &'static Backend, door: &Door, rng: &mut StdRng) -> Result<u32> {
    let (mut raw, _) = intruder(backend, door).await?;
    let speed = backend.data.game.player.move_speed;
    // The bank of saved-up steps, and one tick of measuring error each way.
    let slack = speed * TICK_DT * 10.0 + 0.05;

    // Impossible numbers, in order and at the normal rate.
    let numbers = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        -1e30,
        f32::MIN_POSITIVE,
        1e9,
    ];
    let (first, from) = state(&raw)?;
    let start = Instant::now();
    let mut seq = first;
    for _ in 0..80 {
        seq = seq.wrapping_add(1);
        let mut pick = || numbers[rng.random_range(0..numbers.len())];
        raw.moves(vec![MoveInput {
            seq,
            dir: [pick(), pick()],
            yaw: pick(),
        }])?;
        raw.listen(start + FRAME * (seq - first)).await;
        let (_, at) = state(&raw)?;
        let possible = speed * start.elapsed().as_secs_f32() + slack;
        ensure!(
            distance(from, at) <= possible,
            "impossible numbers moved the character {:.1} m",
            distance(from, at)
        );
    }
    raw.listen(Instant::now() + Duration::from_millis(500))
        .await;
    let (acked, _) = state(&raw)?;
    let applied = acked.wrapping_sub(first);
    ensure!(
        (60..=80).contains(&applied),
        "of 80 absurd inputs the server acknowledged {applied}"
    );

    // Four steps where one is due, back and forth.
    let (from_seq, mut last) = state(&raw)?;
    let start = Instant::now();
    let (mut path, mut sent) = (0.0, 0);
    while start.elapsed() < Duration::from_secs(4) {
        let dir = [
            0.0,
            if (start.elapsed().as_millis() / 500).is_multiple_of(2) {
                1.0
            } else {
                -1.0
            },
        ];
        let inputs = (1..=4)
            .map(|i| MoveInput {
                seq: seq.wrapping_add(i),
                dir,
                yaw: 0.0,
            })
            .collect();
        seq = seq.wrapping_add(4);
        sent += 4;
        raw.moves(inputs)?;
        raw.listen(Instant::now() + Duration::from_millis(30)).await;
        let (_, at) = state(&raw)?;
        path += distance(last, at);
        last = at;
    }
    let possible = speed * start.elapsed().as_secs_f32() + slack;
    let (to_seq, _) = state(&raw)?;
    ensure!(
        path <= possible,
        "sending inputs too fast moved the character {path:.1} m, possible are {possible:.1} m"
    );
    ensure!(
        path > possible * 0.4,
        "inconclusive: the character moved only {path:.1} m"
    );
    println!(
        "{applied} movement inputs with impossible numbers applied harmlessly; {sent} inputs in 4 s \
         ({} consumed) moved {path:.1} m, allowed are {possible:.1} m",
        to_seq.wrapping_sub(from_seq)
    );

    // Numbers out of order, wrong counts, and datagrams that are not movement.
    let still = |seq| MoveInput {
        seq,
        dir: [0.0, 0.0],
        yaw: 0.0,
    };
    let mut datagrams = 0;
    for round in 0..60 {
        match round % 6 {
            0 => raw.moves(vec![])?,
            1 => raw.moves((0..40).map(|i| still(seq.wrapping_add(1000 + i))).collect())?,
            2 => raw.moves(vec![still(u32::MAX), still(0), still(seq), still(seq)])?,
            3 => raw.datagram(random_bytes(rng, 500)),
            4 => raw.datagram(vec![0xff; 1000]),
            _ => {
                let mut bytes = protocol::encode(&ClientDatagram::Move(MoveInputs {
                    inputs: vec![still(seq)],
                }))?;
                bytes.truncate(rng.random_range(1..bytes.len()));
                raw.datagram(bytes);
            }
        }
        datagrams += 1;
        raw.listen(Instant::now() + Duration::from_millis(35)).await;
    }
    ensure!(
        raw.is_alive().await,
        "malformed datagrams ended the session; they should be dropped"
    );
    // Ordinary movement still works.
    let (acked, _) = state(&raw)?;
    let mut newest = acked;
    for _ in 0..40 {
        newest = newest.wrapping_add(1);
        raw.moves(vec![still(newest)])?;
        raw.listen(Instant::now() + FRAME).await;
    }
    raw.listen(Instant::now() + Duration::from_millis(300))
        .await;
    let (now, _) = state(&raw)?;
    ensure!(
        now != acked,
        "after malformed datagrams the server ignores good movement"
    );
    println!("{datagrams} malformed or misnumbered datagrams dropped; ordinary movement still works afterwards");
    Ok(applied)
}

// ------------------------------------------------------------------ floods

async fn floods(backend: &'static Backend, door: &Door) -> Result<()> {
    let (mut raw, account) = intruder(backend, door).await?;
    let start = Instant::now();
    let ping = encode_frame(&ClientMsg::Ping { nonce: 1 })?;
    let batch = ping.repeat(50);
    let mut messages = 0;
    while raw.conn.close_reason().is_none() && start.elapsed() < Duration::from_secs(20) {
        raw.write(&batch).await;
        messages += 50;
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let end = raw.end(Duration::from_secs(5)).await;
    ensure!(
        end == End::Kicked(KickReason::RateLimited),
        "a flood of {messages} messages ended with {end:?}"
    );
    println!(
        "flood of messages: kicked for RateLimited after {} ms",
        start.elapsed().as_millis()
    );

    // The kick is not a ban.
    let mut raw = door
        .enter(&account.ticket(backend).await?.ticket)
        .await
        .context("logging in after the kick")?;
    let start = Instant::now();
    let mut datagrams = 0;
    let bytes = protocol::encode(&ClientDatagram::Move(MoveInputs { inputs: vec![] }))?;
    while raw.conn.close_reason().is_none() && start.elapsed() < Duration::from_secs(20) {
        for _ in 0..4 {
            raw.datagram(bytes.clone());
            datagrams += 1;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let end = raw.end(Duration::from_secs(5)).await;
    ensure!(
        end == End::Kicked(KickReason::RateLimited),
        "a flood of {datagrams} datagrams ended with {end:?}"
    );
    println!(
        "flood of datagrams: kicked for RateLimited after {} ms",
        start.elapsed().as_millis()
    );
    Ok(())
}

/// Hundreds of connections that never say Hello, some stopping in the middle
/// of a frame, while a newcomer joins and plays.
async fn crowd(backend: &'static Backend, door: &Door) -> Result<()> {
    let account = Account::register(backend).await?;
    let ticket = account.ticket(backend).await?;
    let start = Instant::now();
    let mut opening = JoinSet::new();
    for number in 0..CONNECTIONS {
        let door = door.clone();
        opening.spawn(async move {
            let opened = Instant::now();
            let mut raw = door.knock().await?;
            match number % 3 {
                0 => {} // Not even a stream, as far as the server can tell.
                1 => raw.write(&[9]).await,
                _ => raw.write(&frame(&[0; 100])[..50]).await,
            }
            anyhow::Ok((raw, opened))
        });
    }
    let mut open = Vec::new();
    let mut failed = 0;
    while let Some(result) = opening.join_next().await {
        match result.context("a hostile client crashed")? {
            Ok(raw) => open.push(raw),
            Err(error) => {
                failed += 1;
                tracing::warn!("{error:#}");
            }
        }
    }
    let opened_in = start.elapsed();

    let session = account
        .connect_with(backend, &ticket)
        .await
        .context("a newcomer in the crowd")?;
    let mut bot = Bot::with_session(backend, account, session);
    bot.create_character().await?;
    bot.enter_world().await?;
    let walked = bot.walk([0.0, 1.0], 10).await?;
    let still_open = open
        .iter()
        .filter(|(raw, _)| raw.conn.close_reason().is_none())
        .count();
    bot.disconnect().await;
    ensure!(walked.position_changes > 0, "the newcomer could not move");
    println!(
        "{} idle connections opened in {} ms ({failed} failed); a newcomer entered and walked while {still_open} were open",
        open.len(),
        opened_in.as_millis()
    );
    ensure!(
        still_open >= CONNECTIONS / 2,
        "inconclusive: only {still_open} connections were open at once"
    );

    let total = open.len();
    let mut slowest = Duration::ZERO;
    for (raw, opened) in &open {
        let left = (*opened + Duration::from_secs(20)).saturating_duration_since(Instant::now());
        let Ok(error) = tokio::time::timeout(left, raw.conn.closed()).await else {
            bail!("a connection without Hello is still open after 20 s");
        };
        let end = ended(error);
        ensure!(
            end == End::Closed(NO_HELLO),
            "a connection without Hello ended with {end:?}"
        );
        slowest = slowest.max(opened.elapsed());
    }
    println!(
        "all {total} were closed for lack of a Hello within {:.1} s",
        slowest.as_secs_f32()
    );
    Ok(())
}

async fn outside_protocols(backend: &'static Backend, door: &Door, rng: &mut StdRng) -> Result<()> {
    let socket = tokio::net::UdpSocket::bind(if door.addr.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })
    .await?;
    socket.connect(door.addr).await?;
    let mut packets = 0;
    for _ in 0..5000 {
        // Sending can fail while the queue is full; what counts is the total.
        packets += usize::from(socket.send(&random_bytes(rng, 1200)).await.is_ok());
        if packets % 50 == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    let login = LoginClient::new(&backend.ca, &backend.login_url)?;
    let mut refused = 0;
    let (long, huge) = ("a".repeat(1000), "p".repeat(100_000));
    for (name, password) in [
        ("", "password123"),
        ("'; DROP TABLE accounts; --", "password123"),
        ("\u{1F600}\u{202e}\0", "password123"),
        (long.as_str(), "password123"),
        ("Regular1", ""),
        ("Regular2", huge.as_str()),
    ] {
        match login.register(name, password).await {
            Err(LoginError::InvalidUsername | LoginError::InvalidPassword) => refused += 1,
            Err(LoginError::UnexpectedAnswer {
                status: 400..=499, ..
            }) => refused += 1,
            other => bail!("registering {name:.20?} gave {other:?}"),
        }
    }
    let address = backend
        .login_url
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let mut streams = 0;
    for _ in 0..50 {
        let mut tcp = tokio::net::TcpStream::connect(address).await?;
        // The server may hang up in the middle.
        streams += usize::from(tcp.write_all(&random_bytes(rng, 4000)).await.is_ok());
    }
    Account::register(backend)
        .await
        .context("registering after garbage on the login port")?;
    println!(
        "{packets} random UDP packets to the gateway, {streams} random TCP streams and {refused} absurd \
         registrations to login: refused or ignored"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_breaks_the_protocol() {
        let case = |bytes: Vec<u8>, finish| {
            breaks_protocol(&Garbage {
                kind: "",
                bytes,
                finish,
            })
        };
        let good = encode_frame(&ClientMsg::ListCharacters).unwrap();
        assert!(!case(good.clone(), false));
        assert!(!case(good.clone(), true));
        assert!(case(good[..3].to_vec(), true));
        assert!(!case(good[..3].to_vec(), false), "the rest may still come");
        assert!(case([&good[..], &frame(&[0xff])].concat(), false));
        assert!(case(u32::MAX.to_le_bytes().to_vec(), false));
        assert!(case(encode_frame(&hello("x")).unwrap(), false));
    }

    #[test]
    fn a_seed_repeats_its_garbage() {
        let make = || {
            let mut rng = StdRng::seed_from_u64(1);
            (0..50).map(|_| garbage(&mut rng)).collect::<Vec<_>>()
        };
        let all = make();
        assert!(all.iter().zip(make()).all(|(a, b)| a.bytes == b.bytes));
        let breaking = all.iter().filter(|g| breaks_protocol(g)).count();
        assert!(breaking > 25, "{breaking}");
    }
}
