//! Truly simultaneous transactions, below the level at which a character's
//! requests are carried out one after the other. After every round the
//! database must hold exactly one consistent outcome.

use super::*;
use sqlx::postgres::PgPoolOptions;

const ROUNDS: usize = 25;

struct Db {
    pool: PgPool,
    people: Vec<Uuid>,
}

impl Db {
    async fn new(pool: PgPool, people: usize) -> Self {
        let pool = PgPoolOptions::new()
            .max_connections(6)
            .connect_with((*pool.connect_options()).clone())
            .await
            .unwrap();
        let people = sqlx::query_scalar(
            "WITH a AS (INSERT INTO accounts (username, password_hash) VALUES ('acc', 'x') RETURNING id)
             INSERT INTO characters (account_id, name, map_key, pos_x, pos_y, pos_z, hp)
             SELECT a.id, 'Player' || n, 'town', 0, 0, 0, 1 FROM a, generate_series(1, $1) n
             RETURNING id",
        )
        .bind(people as i32)
        .fetch_all(&pool)
        .await
        .unwrap();
        Self { pool, people }
    }

    async fn join(&self, inviter: Uuid, who: Uuid) -> Result<Vec<Uuid>, Failure> {
        join_party(&self.pool, inviter, who, || true, &mut Touched::default()).await
    }

    async fn leave(&self, who: Uuid) -> Result<Remains, Failure> {
        PARTY.leave(&self.pool, who, &mut Touched::default()).await
    }

    async fn party_of(&self, who: Uuid) -> Option<(Uuid, Vec<Uuid>)> {
        let mut db = self.pool.acquire().await.unwrap();
        let party = PARTY.group_of(&mut db, who).await.unwrap()?;
        let locked = PARTY.lock(&mut db, party).await.unwrap().unwrap();
        Some((locked.leader, locked.members))
    }

    /// Every party has 2..=5 members and its leader among them.
    async fn check(&self) {
        let bad: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM parties p WHERE
                (SELECT count(*) FROM party_members m WHERE m.party_id = p.id) NOT BETWEEN 2 AND 5
                OR NOT EXISTS (SELECT 1 FROM party_members m
                               WHERE m.party_id = p.id AND m.character_id = p.leader_id)",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap();
        assert_eq!(bad, 0);
    }

    async fn clear(&self) {
        sqlx::query("DELETE FROM parties")
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

fn refused<T: std::fmt::Debug>(result: &Result<T, Failure>) -> SocialError {
    match result {
        Err(Failure::Refused(e)) => *e,
        other => panic!("{other:?}"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_accept_the_last_place(pool: PgPool) {
    let db = Db::new(pool, 6).await;
    let p = &db.people;
    for _ in 0..ROUNDS {
        for who in &p[1..4] {
            db.join(p[0], *who).await.unwrap();
        }
        let (a, b) = tokio::join!(db.join(p[0], p[4]), db.join(p[0], p[5]));
        let (won, lost) = if a.is_ok() { (a, b) } else { (b, a) };
        assert_eq!(won.unwrap().len(), 5);
        assert_eq!(refused(&lost), SocialError::GroupFull);
        assert_eq!(db.party_of(p[0]).await.unwrap().1.len(), 5);
        db.check().await;
        db.clear().await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_character_joins_two_parties_at_once(pool: PgPool) {
    let db = Db::new(pool, 5).await;
    let p = &db.people;
    for round in 0..ROUNDS {
        // Existing parties in even rounds, new ones in odd rounds.
        if round % 2 == 0 {
            db.join(p[0], p[1]).await.unwrap();
            db.join(p[2], p[3]).await.unwrap();
        }
        let (a, b) = tokio::join!(db.join(p[0], p[4]), db.join(p[2], p[4]));
        let (won, lost) = if a.is_ok() { (a, b) } else { (b, a) };
        assert_eq!(refused(&lost), SocialError::AlreadyInGroup);
        assert_eq!(db.party_of(p[4]).await.unwrap().1, won.unwrap());
        db.check().await;
        db.clear().await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn first_invitations_accepted_at_once_make_one_party(pool: PgPool) {
    let db = Db::new(pool, 4).await;
    let p = &db.people;
    for _ in 0..ROUNDS {
        // Two players accept the first invitations of the same inviter.
        let (a, b) = tokio::join!(db.join(p[0], p[1]), db.join(p[0], p[2]));
        a.unwrap();
        b.unwrap();
        let (leader, members) = db.party_of(p[0]).await.unwrap();
        assert_eq!((leader, members.len(), members[0]), (p[0], 3, p[0]));
        db.check().await;
        db.clear().await;

        // Two players accept each other's invitation.
        let (a, b) = tokio::join!(db.join(p[0], p[1]), db.join(p[1], p[0]));
        assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
        assert_eq!(db.party_of(p[0]).await.unwrap().1.len(), 2);
        db.check().await;
        db.clear().await;
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn accept_against_leave_and_kick(pool: PgPool) {
    let db = Db::new(pool, 4).await;
    let p = &db.people;
    for _ in 0..ROUNDS {
        // The only other member leaves while someone joins.
        db.join(p[0], p[1]).await.unwrap();
        let (joined, left) = tokio::join!(db.join(p[0], p[2]), db.leave(p[1]));
        joined.unwrap();
        left.unwrap();
        assert_eq!(db.party_of(p[0]).await.unwrap(), (p[0], vec![p[0], p[2]]));
        assert!(db.party_of(p[1]).await.is_none());
        db.check().await;
        db.clear().await;

        // The same with a kick.
        db.join(p[0], p[1]).await.unwrap();
        let mut touched = Touched::default();
        let kick = PARTY.kick(&db.pool, p[0], p[1], &mut touched);
        let (joined, kicked) = tokio::join!(db.join(p[0], p[2]), kick);
        joined.unwrap();
        kicked.unwrap();
        assert_eq!(db.party_of(p[0]).await.unwrap().1, [p[0], p[2]]);
        db.check().await;
        db.clear().await;

        // The inviting leader leaves; its invitations are withdrawn first.
        db.join(p[0], p[1]).await.unwrap();
        db.join(p[0], p[3]).await.unwrap();
        let mut touched = Touched::default();
        let (joined, left) = tokio::join!(
            join_party(&db.pool, p[0], p[2], || false, &mut touched),
            db.leave(p[0])
        );
        assert_eq!(refused(&joined), SocialError::NoInvite);
        left.unwrap();
        assert!(db.party_of(p[0]).await.is_none());
        assert_eq!(db.party_of(p[1]).await.unwrap(), (p[1], vec![p[1], p[3]]));
        db.check().await;
        db.clear().await;

        // Kicked and leaving at the same moment.
        db.join(p[0], p[1]).await.unwrap();
        db.join(p[0], p[2]).await.unwrap();
        let mut touched = Touched::default();
        let kick = PARTY.kick(&db.pool, p[0], p[1], &mut touched);
        let (kicked, left) = tokio::join!(kick, db.leave(p[1]));
        match (&kicked, &left) {
            (Ok(_), lost) => assert_eq!(refused(lost), SocialError::NotInParty),
            (lost, Ok(_)) => assert_eq!(refused(lost), SocialError::NoSuchPlayer),
            other => panic!("{other:?}"),
        }
        db.check().await;
        // Everyone leaves at once.
        let _ = tokio::join!(db.leave(p[0]), db.leave(p[2]));
        let parties: i64 = sqlx::query_scalar("SELECT count(*) FROM parties")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!(parties, 0);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn guilds_created_at_once(pool: PgPool) {
    let db = Db::new(pool, 2).await;
    let p = &db.people;
    for round in 0..ROUNDS {
        let (mut t1, mut t2) = (Touched::default(), Touched::default());
        // Same name in different spelling.
        let (lower, upper) = (format!("wolves {round}"), format!("WOLVES {round}"));
        let (a, b) = tokio::join!(
            create_guild(&db.pool, p[0], &lower, &mut t1),
            create_guild(&db.pool, p[1], &upper, &mut t2)
        );
        let (winner, lost) = if a.is_ok() { (p[0], b) } else { (p[1], a) };
        assert_eq!(refused(&lost), SocialError::NameTaken);
        let guilds: Vec<(Uuid, i64)> =
            sqlx::query_as("SELECT leader_id, (SELECT count(*) FROM guild_members) FROM guilds")
                .fetch_all(&db.pool)
                .await
                .unwrap();
        assert_eq!(guilds, [(winner, 1)]);
        GUILD
            .leave(&db.pool, winner, &mut Touched::default())
            .await
            .unwrap();

        // One character, two guilds.
        let (a, b) = tokio::join!(
            create_guild(&db.pool, p[0], "Bears", &mut t1),
            create_guild(&db.pool, p[0], "Lions", &mut t2)
        );
        let lost = if a.is_ok() { b } else { a };
        assert_eq!(refused(&lost), SocialError::AlreadyInGuild);
        let guilds: i64 = sqlx::query_scalar("SELECT count(*) FROM guilds")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!(guilds, 1);
        GUILD
            .leave(&db.pool, p[0], &mut Touched::default())
            .await
            .unwrap();
    }
}
