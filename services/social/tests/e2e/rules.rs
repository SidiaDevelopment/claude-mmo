//! The rules: every request with its success and its errors, and who is told
//! what.

use std::time::Duration;

use crate::support::*;
use protocol::SocialError::*;
use protocol::{
    SocialEvent, SocialNotice, SocialRequest, SocialState, MAX_FRIENDS, MAX_GUILD_SIZE, MAX_IGNORES,
};
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "../../migrations")]
async fn friends(pool: PgPool) {
    let env = Env::new(pool).await;
    let bob = env.character("Bob").await;
    let alice = env.character("Alice").await;
    assert_eq!(env.enter(&alice, "town").await, SocialState::default());

    env.refused(&alice, friend_add("Nobody"), NoSuchPlayer)
        .await;
    env.refused(&alice, friend_add("aLiCe"), SelfTarget).await;
    env.refused(&alice, friend_remove("Bob"), NotListed).await;
    env.refused(&alice, friend_remove("Nobody"), NoSuchPlayer)
        .await;

    // Offline friends can be added; names are matched in any spelling.
    env.ask(&alice, friend_add("bOB")).await;
    let state = env.state(&alice, |_| true).await;
    assert_eq!(state.friends, [off("Bob")]);
    env.refused(&alice, friend_add("Bob"), AlreadyListed).await;

    // Bob does not list Alice: she hears of him, he not of her.
    env.enter(&bob, "town").await;
    let events = env.gateway.drain(&alice).await;
    let online = SocialNotice::FriendOnline { name: "Bob".into() };
    assert_eq!(events[0], SocialEvent::Notice(online));
    assert!(
        matches!(&events[1..], [SocialEvent::State(s)] if s.friends == [on("Bob", "town")]),
        "{events:?}"
    );
    env.gateway.online(&bob, "meadow").await;
    let events = env.gateway.drain(&alice).await;
    assert!(
        matches!(&events[..], [SocialEvent::State(s)] if s.friends == [on("Bob", "meadow")]),
        "a map change is no notice: {events:?}"
    );
    env.gateway.offline(&bob).await;
    let events = env.gateway.drain(&alice).await;
    let offline = SocialNotice::FriendOffline { name: "Bob".into() };
    assert_eq!(events[0], SocialEvent::Notice(offline));
    assert!(matches!(&events[1..], [SocialEvent::State(s)] if s.friends == [off("Bob")]));
    env.enter(&bob, "town").await;
    env.gateway.drain(&bob).await;
    env.gateway.offline(&alice).await;
    env.enter(&alice, "town").await;
    assert_eq!(env.gateway.drain(&bob).await, [], "he does not list her");

    env.ask(&alice, friend_remove("BOB")).await;
    env.state(&alice, |s| s.friends.is_empty()).await;
    env.gateway.offline(&bob).await;
    assert_eq!(env.gateway.drain(&alice).await, []);
}

#[sqlx::test(migrations = "../../migrations")]
async fn ignores(pool: PgPool) {
    let env = Env::new(pool).await;
    let (alice, bob) = (env.player("Alice").await, env.player("Bob").await);
    env.refused(&alice, ignore_add("Nobody"), NoSuchPlayer)
        .await;
    env.refused(&alice, ignore_add("Alice"), SelfTarget).await;
    env.refused(&alice, ignore_remove("Bob"), NotListed).await;
    env.ask(&alice, ignore_add("bob")).await;
    let state = env.state(&alice, |_| true).await;
    assert_eq!(state.ignores, ["Bob"]);
    env.refused(&alice, ignore_add("Bob"), AlreadyListed).await;
    assert_eq!(
        env.context(&alice).await.ignored_character_ids,
        [bob.character.to_string()]
    );
    env.ask(&alice, ignore_remove("BOB")).await;
    env.state(&alice, |s| s.ignores.is_empty()).await;
    assert_eq!(env.gateway.drain(&bob).await, [], "Bob learns nothing");
}

#[sqlx::test(migrations = "../../migrations")]
async fn lists_are_limited(pool: PgPool) {
    let env = Env::new(pool).await;
    let alice = env.player("Alice").await;
    for i in 0..=MAX_FRIENDS.max(MAX_IGNORES) {
        env.character(&format!("Num{i}")).await;
    }
    // One less by hand, the last through the service.
    for sql in [
        "INSERT INTO friends SELECT $1, id FROM characters
         WHERE id <> $1 AND name NOT IN ('Num0', 'Num1') LIMIT 49",
        "INSERT INTO ignores SELECT $1, id FROM characters
         WHERE id <> $1 AND name NOT IN ('Num0', 'Num1') LIMIT 49",
    ] {
        sqlx::query(sql)
            .bind(alice.character)
            .execute(&env.pool)
            .await
            .unwrap();
    }
    env.ask(&alice, friend_add("Num0")).await;
    env.state(&alice, |s| s.friends.len() == MAX_FRIENDS).await;
    env.refused(&alice, friend_add("Num1"), ListFull).await;
    env.refused(&alice, friend_add("Num0"), AlreadyListed).await;
    env.ask(&alice, ignore_add("Num0")).await;
    env.state(&alice, |s| s.ignores.len() == MAX_IGNORES).await;
    env.refused(&alice, ignore_add("Num1"), ListFull).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn party_from_invitation_to_end(pool: PgPool) {
    let env = Env::new(pool).await;
    let (a, b, c, d) = (
        env.player("Anna").await,
        env.player("Bert").await,
        env.player("Cleo").await,
        env.player("Dora").await,
    );
    let e = env.character("Emil").await;

    // Nothing to answer, nothing to leave.
    env.refused(&a, SocialRequest::PartyLeave, NotInParty).await;
    env.refused(&a, party_kick(&b), NotInParty).await;
    env.refused(&a, party_accept(&b), NoInvite).await;
    let decline = |from: &str| SocialRequest::PartyDecline { from: from.into() };
    env.refused(&a, decline("Bert"), NoInvite).await;
    // Whom one cannot invite.
    env.refused(&a, party_invite(&a), SelfTarget).await;
    env.refused(&a, party_invite(&e), Offline).await;
    let nobody = SocialRequest::PartyInvite {
        name: "Nobody".into(),
    };
    env.refused(&a, nobody, NoSuchPlayer).await;

    // Declined: the inviter is told, the party is not created.
    env.ask(&a, party_invite(&b)).await;
    let invited = SocialEvent::PartyInvited {
        from: "Anna".into(),
    };
    assert_eq!(env.gateway.next(&b).await, invited);
    env.ask(&b, decline("aNNa")).await;
    let declined = SocialNotice::PartyInviteDeclined {
        name: "Bert".into(),
    };
    assert_eq!(env.gateway.next(&a).await, SocialEvent::Notice(declined));
    env.refused(&b, party_accept(&a), NoInvite).await;
    assert_eq!(env.count("SELECT count(*) FROM parties").await, 0);

    // Accepted: both get the notice, then the state.
    env.ask(&a, party_invite(&b)).await;
    assert_eq!(env.gateway.next(&b).await, invited);
    env.ask(
        &b,
        SocialRequest::PartyAccept {
            from: "ANNA".into(),
        },
    )
    .await;
    for client in [&a, &b] {
        let joined = SocialNotice::PartyJoined {
            name: "Bert".into(),
        };
        assert_eq!(env.gateway.next(client).await, SocialEvent::Notice(joined));
        let state = env.state(client, |_| true).await;
        let party = state.party.unwrap();
        assert_eq!((party.name.as_str(), party.leader.as_str()), ("", "Anna"));
        assert_eq!(party.members, [on("Anna", "town"), on("Bert", "town")]);
    }
    env.refused(&b, party_accept(&a), NoInvite).await;

    // Only the leader invites and kicks; players in a party are not invited.
    env.refused(&b, party_invite(&c), NotLeader).await;
    env.refused(&b, party_kick(&a), NotLeader).await;
    env.refused(&a, party_kick(&a), SelfTarget).await;
    env.refused(&a, party_kick(&c), NoSuchPlayer).await;
    env.refused(&a, party_invite(&b), AlreadyInGroup).await;
    env.refused(&c, party_invite(&b), AlreadyInGroup).await;

    env.team_up(&a, &c).await;
    env.team_up(&a, &d).await;
    env.enter(&e, "town").await;
    env.team_up(&a, &e).await;
    let f = env.player("Finn").await;
    env.refused(&a, party_invite(&f), GroupFull).await;

    // Members see each other's map.
    env.gateway.online(&b, "meadow").await;
    let state = env
        .state(&e, |s| {
            s.party
                .as_ref()
                .is_some_and(|p| p.members[1].map.as_deref() == Some("meadow"))
        })
        .await;
    assert_eq!(party(&state), ["Anna", "Bert", "Cleo", "Dora", "Emil"]);

    // Going offline does not end the membership.
    env.gateway.offline(&e).await;
    let offline = |s: &SocialState| {
        s.party
            .as_ref()
            .is_some_and(|p| p.members[4] == off("Emil"))
    };
    env.state(&a, offline).await;
    env.enter(&e, "town").await;

    // Kicked: everybody including the one who is gone is told.
    env.ask(&a, party_kick(&e)).await;
    for client in [&a, &b, &c, &d, &e] {
        env.notice(
            client,
            SocialNotice::PartyKicked {
                name: "Emil".into(),
            },
        )
        .await;
    }
    env.state(&e, |s| s.party.is_none()).await;
    env.state(&d, |s| party(s).len() == 4).await;

    // The leader leaves: the member who joined first leads.
    env.ask(&a, SocialRequest::PartyLeave).await;
    for client in [&a, &b, &c, &d] {
        env.notice(
            client,
            SocialNotice::PartyLeft {
                name: "Anna".into(),
            },
        )
        .await;
    }
    env.state(&a, |s| s.party.is_none()).await;
    let state = env.state(&d, |s| party(s).len() == 3).await;
    assert_eq!(state.party.unwrap().leader, "Bert");
    env.ask(&b, party_kick(&c)).await;
    env.notice(
        &d,
        SocialNotice::PartyKicked {
            name: "Cleo".into(),
        },
    )
    .await;

    // One member left: the party ends.
    env.ask(&d, SocialRequest::PartyLeave).await;
    env.notice(
        &b,
        SocialNotice::PartyLeft {
            name: "Dora".into(),
        },
    )
    .await;
    let next = env.gateway.next(&b).await;
    assert_eq!(next, SocialEvent::Notice(SocialNotice::PartyDisbanded));
    env.state(&b, |s| s.party.is_none()).await;
    assert_eq!(env.count("SELECT count(*) FROM parties").await, 0);
    assert_eq!(env.count("SELECT count(*) FROM party_members").await, 0);
    let events = env.gateway.drain(&d).await;
    assert!(!events.contains(&SocialEvent::Notice(SocialNotice::PartyDisbanded)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn invitations(pool: PgPool) {
    let mut config = test_config();
    config.invite_lifetime = Duration::from_millis(1500);
    config.invite_repeat = Duration::from_millis(400);
    let env = Env::with(pool, config).await;
    let (a, b, c) = (
        env.player("Anna").await,
        env.player("Bert").await,
        env.player("Cleo").await,
    );
    // Repeating it at once is accepted but does not reach the other again.
    for _ in 0..20 {
        env.ask(&a, party_invite(&b)).await;
    }
    let invited = SocialEvent::PartyInvited {
        from: "Anna".into(),
    };
    assert_eq!(env.gateway.drain(&b).await, std::slice::from_ref(&invited));
    assert_eq!(env.gateway.drain(&a).await, [], "no refusals");
    tokio::time::sleep(Duration::from_millis(400)).await;
    env.ask(&a, party_invite(&b)).await;
    assert_eq!(env.gateway.next(&b).await, invited);

    // They expire.
    tokio::time::sleep(Duration::from_millis(1600)).await;
    env.refused(&b, party_accept(&a), NoInvite).await;

    // An invitation to someone who ignores the inviter looks unanswered.
    env.ask(&b, ignore_add("Anna")).await;
    env.state(&b, |s| !s.ignores.is_empty()).await;
    env.ask(&a, party_invite(&b)).await;
    env.found_guild(&a, "Owls").await;
    env.ask(&a, guild_invite(&b)).await;
    assert_eq!(env.gateway.drain(&a).await, []);
    assert_eq!(env.gateway.drain(&b).await, []);
    env.refused(&b, party_accept(&a), NoInvite).await;
    let owls = SocialRequest::GuildAccept {
        guild: "Owls".into(),
    };
    env.refused(&b, owls, NoInvite).await;

    // Ignoring someone ends that player's open invitations.
    env.ask(&c, party_invite(&b)).await;
    env.gateway.next(&b).await;
    env.ask(&b, ignore_add("Cleo")).await;
    env.refused(&b, party_accept(&c), NoInvite).await;

    // Leaving withdraws the open invitations of the one who leaves.
    let d = env.player("Dora").await;
    env.team_up(&a, &c).await;
    env.ask(&a, party_invite(&d)).await;
    env.gateway.next(&d).await;
    env.ask(&a, SocialRequest::PartyLeave).await;
    env.state(&a, |s| s.party.is_none()).await;
    env.refused(&d, party_accept(&a), NoInvite).await;

    // Whoever accepts an invitation is no leader any more: its own
    // invitations are void.
    env.ask(&c, party_invite(&d)).await;
    env.gateway
        .next_where(&d, |e| matches!(e, SocialEvent::PartyInvited { .. }))
        .await;
    env.team_up(&a, &c).await;
    env.refused(&d, party_accept(&c), NoInvite).await;

    // Gone after the invited player has been offline.
    env.ask(&a, party_invite(&d)).await;
    env.gateway.next(&d).await;
    env.gateway.offline(&d).await;
    env.enter(&d, "town").await;
    env.refused(&d, party_accept(&a), NoInvite).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_full_party_can_be_joined_once_there_is_room(pool: PgPool) {
    let env = Env::new(pool).await;
    let mut p = Vec::new();
    for i in 0..6 {
        p.push(env.player(&format!("P{i}x")).await);
    }
    for who in &p[1..4] {
        env.team_up(&p[0], who).await;
    }
    for who in &p[4..] {
        env.ask(&p[0], party_invite(who)).await;
        env.gateway.next(who).await;
    }
    // Both accept the last place at the same time.
    env.ask(&p[4], party_accept(&p[0])).await;
    env.ask(&p[5], party_accept(&p[0])).await;
    let (e4, e5) = (env.gateway.next(&p[4]).await, env.gateway.next(&p[5]).await);
    let full = SocialEvent::RequestFailed { error: GroupFull };
    let loser = if e4 == full {
        assert_ne!(e5, full);
        &p[4]
    } else {
        assert_eq!(e5, full);
        &p[5]
    };
    assert_eq!(env.count("SELECT count(*) FROM party_members").await, 5);
    // The invitation is still open.
    env.ask(&p[0], party_kick(&p[1])).await;
    env.notice(&p[1], SocialNotice::PartyKicked { name: "P1x".into() })
        .await;
    env.ask(loser, party_accept(&p[0])).await;
    env.state(loser, |s| party(s).len() == 5).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_invitations_accepted_together(pool: PgPool) {
    let env = Env::new(pool).await;
    let (a, b, c) = (
        env.player("Anna").await,
        env.player("Bert").await,
        env.player("Cleo").await,
    );
    for leader in [&a, &b] {
        env.ask(leader, party_invite(&c)).await;
        env.gateway.next(&c).await;
    }
    env.ask(&c, party_accept(&a)).await;
    env.ask(&c, party_accept(&b)).await;
    let events = env.gateway.drain(&c).await;
    let failed = SocialEvent::RequestFailed {
        error: AlreadyInGroup,
    };
    assert_eq!(events.iter().filter(|e| **e == failed).count(), 1);
    assert_eq!(env.count("SELECT count(*) FROM party_members").await, 2);
    assert_eq!(env.count("SELECT count(*) FROM parties").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn guild_from_creation_to_end(pool: PgPool) {
    let env = Env::new(pool).await;
    let (a, b, c) = (
        env.player("Anna").await,
        env.player("Bert").await,
        env.player("Cleo").await,
    );
    let d = env.character("Dora").await;
    let create = |name: &str| SocialRequest::GuildCreate { name: name.into() };
    let accept = |guild: &str| SocialRequest::GuildAccept {
        guild: guild.into(),
    };

    for name in [
        "", "ab", " abc", "abc ", "a  b", "abc!", "Größe", "a\u{0}bc",
    ] {
        env.refused(&a, create(name), InvalidName).await;
    }
    env.refused(&a, create(&"x".repeat(21)), InvalidName).await;
    env.refused(&a, SocialRequest::GuildLeave, NotInGuild).await;
    env.refused(&a, guild_kick(&b), NotInGuild).await;
    env.refused(&a, guild_invite(&b), NotInGuild).await;
    env.refused(&a, accept("Night Owls"), NoInvite).await;

    env.ask(&a, create("Night Owls")).await;
    let joined = SocialNotice::GuildJoined {
        name: "Anna".into(),
    };
    assert_eq!(env.gateway.next(&a).await, SocialEvent::Notice(joined));
    let guild = env.state(&a, |_| true).await.guild.unwrap();
    assert_eq!(
        (guild.name.as_str(), guild.leader.as_str()),
        ("Night Owls", "Anna")
    );
    assert_eq!(guild.members, [on("Anna", "town")]);
    env.refused(&a, create("Other"), AlreadyInGuild).await;
    env.refused(&b, create("nIGHT oWLS"), NameTaken).await;

    env.refused(&a, guild_invite(&a), SelfTarget).await;
    env.refused(&a, guild_invite(&d), Offline).await;
    env.ask(&a, guild_invite(&b)).await;
    let invited = SocialEvent::GuildInvited {
        guild: "Night Owls".into(),
        from: "Anna".into(),
    };
    assert_eq!(env.gateway.next(&b).await, invited);
    let decline = SocialRequest::GuildDecline {
        guild: "night owls".into(),
    };
    env.ask(&b, decline.clone()).await;
    env.notice(
        &a,
        SocialNotice::GuildInviteDeclined {
            name: "Bert".into(),
        },
    )
    .await;
    env.refused(&b, decline, NoInvite).await;
    env.ask(&a, guild_invite(&b)).await;
    assert_eq!(env.gateway.next(&b).await, invited);
    env.ask(&b, accept("NIGHT OWLS")).await;
    for client in [&a, &b] {
        env.notice(
            client,
            SocialNotice::GuildJoined {
                name: "Bert".into(),
            },
        )
        .await;
        env.state(client, |s| guild_names(s) == ["Anna", "Bert"])
            .await;
    }
    env.refused(&b, guild_invite(&c), NotLeader).await;
    env.refused(&b, guild_kick(&a), NotLeader).await;
    env.refused(&a, guild_kick(&c), NoSuchPlayer).await;
    env.refused(&a, guild_invite(&b), AlreadyInGroup).await;

    // Accepting while in another guild; possible after leaving it.
    env.ask(&a, guild_invite(&c)).await;
    env.gateway.next(&c).await;
    env.found_guild(&c, "Solo").await;
    env.refused(&c, accept("Night Owls"), AlreadyInGuild).await;
    env.ask(&c, SocialRequest::GuildLeave).await;
    env.state(&c, |s| s.guild.is_none()).await;
    assert_eq!(
        env.count("SELECT count(*) FROM guilds").await,
        1,
        "Solo is deleted"
    );
    env.ask(&c, accept("Night Owls")).await;
    env.state(&c, |s| guild_names(s).len() == 3).await;

    // Members see presence, whether friends or not.
    env.gateway.offline(&c).await;
    env.state(&b, |s| {
        s.guild
            .as_ref()
            .is_some_and(|g| g.members[2] == off("Cleo"))
    })
    .await;
    env.enter(&c, "meadow").await;
    env.state(&b, |s| {
        s.guild
            .as_ref()
            .is_some_and(|g| g.members[2] == on("Cleo", "meadow"))
    })
    .await;

    // Succession, kick, and the end.
    env.ask(&a, SocialRequest::GuildLeave).await;
    env.notice(
        &c,
        SocialNotice::GuildLeft {
            name: "Anna".into(),
        },
    )
    .await;
    let state = env.state(&c, |s| guild_names(s) == ["Bert", "Cleo"]).await;
    assert_eq!(state.guild.unwrap().leader, "Bert");
    env.ask(&b, guild_kick(&c)).await;
    env.notice(
        &c,
        SocialNotice::GuildKicked {
            name: "Cleo".into(),
        },
    )
    .await;
    env.state(&c, |s| s.guild.is_none()).await;
    env.ask(&b, SocialRequest::GuildLeave).await;
    env.state(&b, |s| s.guild.is_none()).await;
    assert_eq!(env.count("SELECT count(*) FROM guilds").await, 0);
    assert_eq!(env.count("SELECT count(*) FROM guild_members").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn guild_size_is_limited(pool: PgPool) {
    let env = Env::new(pool).await;
    let (a, b, c) = (
        env.player("Anna").await,
        env.player("Bert").await,
        env.player("Cleo").await,
    );
    env.found_guild(&a, "Owls").await;
    for who in [&b, &c] {
        env.ask(&a, guild_invite(who)).await;
        env.gateway.next(who).await;
    }
    for i in 0..MAX_GUILD_SIZE - 2 {
        let member = env.character(&format!("Num{i}")).await;
        sqlx::query("INSERT INTO guild_members SELECT id, $1, now() FROM guilds")
            .bind(member.character)
            .execute(&env.pool)
            .await
            .unwrap();
    }
    // One place left, two accept at the same time.
    for who in [&b, &c] {
        let accept = SocialRequest::GuildAccept {
            guild: "Owls".into(),
        };
        env.ask(who, accept).await;
    }
    let full = SocialEvent::RequestFailed { error: GroupFull };
    let (eb, ec) = (env.gateway.next(&b).await, env.gateway.next(&c).await);
    assert!((eb == full) != (ec == full), "{eb:?} {ec:?}");
    let size = env.count("SELECT count(*) FROM guild_members").await;
    assert_eq!(size, MAX_GUILD_SIZE as i64);
    let d = env.player("Dora").await;
    env.refused(&a, guild_invite(&d), GroupFull).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn same_guild_name_at_the_same_time(pool: PgPool) {
    let env = Env::new(pool).await;
    let mut players = Vec::new();
    for i in 0..6 {
        players.push(env.player(&format!("P{i}x")).await);
    }
    for player in &players {
        let create = SocialRequest::GuildCreate {
            name: "Owls".into(),
        };
        env.ask(player, create).await;
    }
    let mut winners = 0;
    for player in &players {
        match env.gateway.next(player).await {
            SocialEvent::RequestFailed { error } => assert_eq!(error, NameTaken),
            _ => winners += 1,
        }
    }
    assert_eq!(winners, 1);
    assert_eq!(env.count("SELECT count(*) FROM guilds").await, 1);
    assert_eq!(env.count("SELECT count(*) FROM guild_members").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn sessions(pool: PgPool) {
    let env = Env::new(pool).await;
    let (alice, bob) = (env.player("Alice").await, env.player("Bob").await);
    env.ask(&bob, friend_add("Alice")).await;
    env.state(&bob, |s| !s.friends.is_empty()).await;

    // Refresh answers with the state, also when nothing has changed.
    env.ask(&bob, SocialRequest::Refresh).await;
    let state = env.state(&bob, |_| true).await;
    assert_eq!(state.friends, [on("Alice", "town")]);

    // A newer session of the same character replaces the older one: no
    // notices, the older session is not in the world any more.
    let mut newer = alice.clone();
    newer.session = Uuid::new_v4();
    env.enter(&newer, "meadow").await;
    env.state(&bob, |s| s.friends == [on("Alice", "meadow")])
        .await;
    env.refused(&alice, SocialRequest::Refresh, NotInWorld)
        .await;
    env.gateway.offline(&alice).await;
    env.ask(&newer, SocialRequest::Refresh).await;
    env.state(&newer, |_| true).await;
    assert_eq!(env.gateway.drain(&bob).await, []);

    // Offline twice is harmless.
    env.gateway.offline(&newer).await;
    env.gateway.offline(&newer).await;
    env.notice(
        &bob,
        SocialNotice::FriendOffline {
            name: "Alice".into(),
        },
    )
    .await;
    env.refused(&newer, SocialRequest::Refresh, NotInWorld)
        .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_guild_invitation_ends_with_the_rights_of_the_inviter(pool: PgPool) {
    let env = Env::new(pool).await;
    let (a, b, c) = (
        env.player("Anna").await,
        env.player("Bert").await,
        env.player("Cleo").await,
    );
    env.found_guild(&a, "Owls").await;
    env.recruit(&a, &b, "Owls").await;
    env.ask(&a, guild_invite(&c)).await;
    env.gateway.next(&c).await;
    env.ask(&a, SocialRequest::GuildLeave).await;
    env.state(&a, |s| s.guild.is_none()).await;
    let accept = SocialRequest::GuildAccept {
        guild: "Owls".into(),
    };
    env.refused(&c, accept, NoInvite).await;
    let members = "SELECT count(*) FROM guild_members";
    assert_eq!(env.count(members).await, 1);
    // The new leader can invite, also while a void invitation is still open.
    env.recruit(&b, &a, "Owls").await;
    env.ask(&b, guild_invite(&c)).await;
    env.gateway.next(&c).await;
    env.ask(&b, SocialRequest::GuildLeave).await;
    env.state(&b, |s| s.guild.is_none()).await;
    env.recruit(&a, &c, "Owls").await;
    assert_eq!(env.count(members).await, 2);
}
