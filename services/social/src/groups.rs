//! Parties and guilds in the database.
//!
//! Every change locks the row of the group first, so changes of one group
//! happen one after the other and always see the current members. Joining
//! two groups at once is prevented by the unique constraints on
//! `character_id`; the loser of such a race runs again and then sees why.

use protocol::{SocialError, MAX_GUILD_SIZE, MAX_PARTY_SIZE};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::failure::{retry, Failure};

/// The statements for parties or for guilds, which work alike.
pub struct Kind {
    pub max: usize,
    /// With fewer members the group ends.
    min: usize,
    not_member: SocialError,
    already_member: SocialError,
    group_of: &'static str,
    lock: &'static str,
    members: &'static str,
    add: &'static str,
    remove: &'static str,
    set_leader: &'static str,
    delete: &'static str,
}

pub static PARTY: Kind = Kind {
    max: MAX_PARTY_SIZE,
    min: 2,
    not_member: SocialError::NotInParty,
    already_member: SocialError::AlreadyInGroup,
    group_of: "SELECT party_id FROM party_members WHERE character_id = $1",
    lock: "SELECT leader_id FROM parties WHERE id = $1 FOR UPDATE",
    members: "SELECT character_id FROM party_members WHERE party_id = $1
              ORDER BY joined_at, character_id",
    // Joining times are strictly increasing: they decide who leads next.
    add: "INSERT INTO party_members (party_id, character_id, joined_at)
          SELECT $1, $2, GREATEST(clock_timestamp(), MAX(joined_at) + interval '1 microsecond')
          FROM party_members WHERE party_id = $1",
    remove: "DELETE FROM party_members WHERE party_id = $1 AND character_id = $2",
    set_leader: "UPDATE parties SET leader_id = $2 WHERE id = $1",
    delete: "DELETE FROM parties WHERE id = $1",
};

pub static GUILD: Kind = Kind {
    max: MAX_GUILD_SIZE,
    min: 1,
    not_member: SocialError::NotInGuild,
    already_member: SocialError::AlreadyInGuild,
    group_of: "SELECT guild_id FROM guild_members WHERE character_id = $1",
    lock: "SELECT leader_id FROM guilds WHERE id = $1 FOR UPDATE",
    members: "SELECT character_id FROM guild_members WHERE guild_id = $1
              ORDER BY joined_at, character_id",
    add: "INSERT INTO guild_members (guild_id, character_id, joined_at)
          SELECT $1, $2, GREATEST(clock_timestamp(), MAX(joined_at) + interval '1 microsecond')
          FROM guild_members WHERE guild_id = $1",
    remove: "DELETE FROM guild_members WHERE guild_id = $1 AND character_id = $2",
    set_leader: "UPDATE guilds SET leader_id = $2 WHERE id = $1",
    delete: "DELETE FROM guilds WHERE id = $1",
};

/// The characters a transaction is about to affect. Filled in before the
/// commit, so that they can be brought up to date even if its outcome is
/// unknown.
#[derive(Debug, Default)]
pub struct Touched {
    /// Those who see something different now.
    pub viewers: Vec<Uuid>,
    /// Those who are in another group than before.
    pub movers: Vec<Uuid>,
}

/// What is left of a group after someone has gone.
#[derive(Debug, PartialEq, Eq)]
pub struct Remains {
    pub members: Vec<Uuid>,
    /// The group is gone; `members` are those who were still in it.
    pub dissolved: bool,
}

/// A group while its row is locked.
struct Locked {
    leader: Uuid,
    members: Vec<Uuid>,
}

impl Kind {
    pub async fn group_of(
        &self,
        db: &mut PgConnection,
        character: Uuid,
    ) -> sqlx::Result<Option<Uuid>> {
        sqlx::query_scalar(self.group_of)
            .bind(character)
            .fetch_optional(db)
            .await
    }

    /// `None`: the group no longer exists.
    async fn lock(&self, db: &mut PgConnection, group: Uuid) -> sqlx::Result<Option<Locked>> {
        let leader: Option<Uuid> = sqlx::query_scalar(self.lock)
            .bind(group)
            .fetch_optional(&mut *db)
            .await?;
        let Some(leader) = leader else {
            return Ok(None);
        };
        let members = sqlx::query_scalar(self.members)
            .bind(group)
            .fetch_all(db)
            .await?;
        Ok(Some(Locked { leader, members }))
    }

    /// Adds a member to a locked group and returns all members.
    async fn add(
        &self,
        db: &mut PgConnection,
        group: Uuid,
        locked: Locked,
        who: Uuid,
    ) -> Result<Vec<Uuid>, Failure> {
        let mut members = locked.members;
        if members.len() >= self.max {
            return Err(SocialError::GroupFull.into());
        }
        sqlx::query(self.add)
            .bind(group)
            .bind(who)
            .execute(db)
            .await?;
        members.push(who);
        Ok(members)
    }

    /// Checks that `leader` may invite, and returns its group, if any.
    pub async fn may_invite(&self, pool: &PgPool, leader: Uuid) -> Result<Option<Uuid>, Failure> {
        retry!(self.try_may_invite(pool, leader))
    }

    async fn try_may_invite(&self, pool: &PgPool, leader: Uuid) -> Result<Option<Uuid>, Failure> {
        let mut tx = pool.begin().await?;
        let Some(group) = self.group_of(&mut tx, leader).await? else {
            return Ok(None);
        };
        let locked = self.lock(&mut tx, group).await?;
        let locked = locked.ok_or(Failure::Conflict)?;
        if locked.leader != leader {
            return Err(SocialError::NotLeader.into());
        }
        if locked.members.len() >= self.max {
            return Err(SocialError::GroupFull.into());
        }
        Ok(Some(group))
    }

    pub async fn leave(
        &self,
        pool: &PgPool,
        who: Uuid,
        touched: &mut Touched,
    ) -> Result<Remains, Failure> {
        retry!(self.try_remove(pool, who, who, touched))
    }

    pub async fn kick(
        &self,
        pool: &PgPool,
        leader: Uuid,
        who: Uuid,
        touched: &mut Touched,
    ) -> Result<Remains, Failure> {
        retry!(self.try_remove(pool, leader, who, touched))
    }

    async fn try_remove(
        &self,
        pool: &PgPool,
        actor: Uuid,
        who: Uuid,
        touched: &mut Touched,
    ) -> Result<Remains, Failure> {
        let mut tx = pool.begin().await?;
        let group = self.group_of(&mut tx, actor).await?;
        let group = group.ok_or(self.not_member)?;
        let locked = self.lock(&mut tx, group).await?;
        let Locked {
            leader,
            mut members,
        } = locked.ok_or(Failure::Conflict)?;
        if !members.contains(&actor) {
            // Removed while this waited for the lock.
            return Err(Failure::Conflict);
        }
        if actor != who {
            if leader != actor {
                return Err(SocialError::NotLeader.into());
            }
            if !members.contains(&who) {
                return Err(SocialError::NoSuchPlayer.into());
            }
        }
        touched.viewers.clone_from(&members);
        members.retain(|m| *m != who);
        touched.movers = vec![who];

        let dissolved = members.len() < self.min;
        if dissolved {
            touched.movers.extend(&members);
            sqlx::query(self.delete)
                .bind(group)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query(self.remove)
                .bind(group)
                .bind(who)
                .execute(&mut *tx)
                .await?;
            if let (true, Some(next)) = (leader == who, members.first()) {
                sqlx::query(self.set_leader)
                    .bind(group)
                    .bind(next)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(Remains { members, dissolved })
    }
}

/// `who` joins the party of `inviter`, which is created if `inviter` is in
/// none. Returns all members. `still_open` tells whether the invitation has
/// not been withdrawn in the meantime.
pub async fn join_party(
    pool: &PgPool,
    inviter: Uuid,
    who: Uuid,
    still_open: impl Fn() -> bool,
    touched: &mut Touched,
) -> Result<Vec<Uuid>, Failure> {
    retry!(try_join_party(pool, inviter, who, &still_open, touched))
}

async fn try_join_party(
    pool: &PgPool,
    inviter: Uuid,
    who: Uuid,
    still_open: &impl Fn() -> bool,
    touched: &mut Touched,
) -> Result<Vec<Uuid>, Failure> {
    let mut tx = pool.begin().await?;
    if PARTY.group_of(&mut tx, who).await?.is_some() {
        return Err(PARTY.already_member.into());
    }
    let members = match PARTY.group_of(&mut tx, inviter).await? {
        Some(party) => {
            let locked = PARTY.lock(&mut tx, party).await?;
            let locked = locked.ok_or(Failure::Conflict)?;
            if locked.leader != inviter {
                return Err(SocialError::NoInvite.into());
            }
            touched.movers = vec![who];
            PARTY.add(&mut tx, party, locked, who).await?
        }
        None => {
            touched.movers = vec![inviter, who];
            create_party(&mut tx, inviter, who).await?;
            vec![inviter, who]
        }
    };
    if !still_open() {
        return Err(SocialError::NoInvite.into());
    }
    touched.viewers.clone_from(&members);
    tx.commit().await?;
    Ok(members)
}

async fn create_party(db: &mut PgConnection, leader: Uuid, second: Uuid) -> sqlx::Result<()> {
    let party = Uuid::new_v4();
    sqlx::query("INSERT INTO parties (id, leader_id) VALUES ($1, $2)")
        .bind(party)
        .bind(leader)
        .execute(&mut *db)
        .await?;
    // Always in the same order, so that two players accepting each other's
    // invitation wait for one another instead of deadlocking.
    let mut members = [(leader, 0.0), (second, 0.000_001)];
    members.sort_by_key(|(id, _)| *id);
    for (member, delay) in members {
        sqlx::query(
            "INSERT INTO party_members (party_id, character_id, joined_at)
             VALUES ($1, $2, now() + make_interval(secs => $3))",
        )
        .bind(party)
        .bind(member)
        .bind(delay)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// `who` joins an existing guild, which `inviter` must (still) lead. Returns
/// all members.
pub async fn join_guild(
    pool: &PgPool,
    guild: Uuid,
    inviter: Uuid,
    who: Uuid,
    touched: &mut Touched,
) -> Result<Vec<Uuid>, Failure> {
    retry!(try_join_guild(pool, guild, inviter, who, touched))
}

async fn try_join_guild(
    pool: &PgPool,
    guild: Uuid,
    inviter: Uuid,
    who: Uuid,
    touched: &mut Touched,
) -> Result<Vec<Uuid>, Failure> {
    let mut tx = pool.begin().await?;
    if GUILD.group_of(&mut tx, who).await?.is_some() {
        return Err(GUILD.already_member.into());
    }
    let locked = GUILD.lock(&mut tx, guild).await?;
    let locked = locked.ok_or(SocialError::NoInvite)?;
    if locked.leader != inviter {
        return Err(SocialError::NoInvite.into());
    }
    touched.movers = vec![who];
    let members = GUILD.add(&mut tx, guild, locked, who).await?;
    touched.viewers.clone_from(&members);
    tx.commit().await?;
    Ok(members)
}

/// `name` must be a valid guild name.
pub async fn create_guild(
    pool: &PgPool,
    leader: Uuid,
    name: &str,
    touched: &mut Touched,
) -> Result<(), Failure> {
    retry!(try_create_guild(pool, leader, name, touched))
}

async fn try_create_guild(
    pool: &PgPool,
    leader: Uuid,
    name: &str,
    touched: &mut Touched,
) -> Result<(), Failure> {
    let mut tx = pool.begin().await?;
    if GUILD.group_of(&mut tx, leader).await?.is_some() {
        return Err(GUILD.already_member.into());
    }
    let guild: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO guilds (name, leader_id) VALUES ($1, $2)
         ON CONFLICT (name_lower) DO NOTHING RETURNING id",
    )
    .bind(name)
    .bind(leader)
    .fetch_optional(&mut *tx)
    .await?;
    let guild = guild.ok_or(SocialError::NameTaken)?;
    sqlx::query("INSERT INTO guild_members (guild_id, character_id) VALUES ($1, $2)")
        .bind(guild)
        .bind(leader)
        .execute(&mut *tx)
        .await?;
    *touched = Touched {
        viewers: vec![leader],
        movers: vec![leader],
    };
    tx.commit().await?;
    Ok(())
}

/// Name of a guild, or `None` if it no longer exists.
pub async fn guild_name(pool: &PgPool, guild: Uuid) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT name FROM guilds WHERE id = $1")
        .bind(guild)
        .fetch_optional(pool)
        .await
}

#[cfg(test)]
mod tests;
