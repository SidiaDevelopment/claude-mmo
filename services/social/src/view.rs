//! Builds the `SocialState` of a character from the database and the current
//! presence.

use std::collections::HashMap;

use edge_link::Players;
use protocol::{GroupView, MemberView, SocialState};
use sqlx::PgPool;
use uuid::Uuid;

/// The part of a character's `SocialState` that is stored.
#[derive(Default)]
pub struct Stored {
    friends: Vec<(Uuid, String)>,
    ignores: Vec<String>,
    party: Vec<Member>,
    guild: Vec<Member>,
}

#[derive(sqlx::FromRow)]
struct Member {
    group_name: String,
    leader_id: Uuid,
    id: Uuid,
    name: String,
}

impl Stored {
    pub async fn load(pool: &PgPool, character: Uuid) -> sqlx::Result<Self> {
        let mut db = pool.acquire().await?;
        let friends = sqlx::query_as(
            "SELECT c.id, c.name FROM friends f JOIN characters c ON c.id = f.friend_id
             WHERE f.character_id = $1 ORDER BY c.name_lower",
        )
        .bind(character)
        .fetch_all(&mut *db)
        .await?;
        let ignores = sqlx::query_scalar(
            "SELECT c.name FROM ignores i JOIN characters c ON c.id = i.ignored_id
             WHERE i.character_id = $1 ORDER BY c.name_lower",
        )
        .bind(character)
        .fetch_all(&mut *db)
        .await?;
        // Leader and members in one statement, so that they fit together.
        let party = sqlx::query_as(
            "SELECT '' AS group_name, p.leader_id, c.id, c.name
             FROM party_members me
             JOIN parties p ON p.id = me.party_id
             JOIN party_members m ON m.party_id = p.id
             JOIN characters c ON c.id = m.character_id
             WHERE me.character_id = $1 ORDER BY m.joined_at, c.id",
        )
        .bind(character)
        .fetch_all(&mut *db)
        .await?;
        let guild = sqlx::query_as(
            "SELECT g.name AS group_name, g.leader_id, c.id, c.name
             FROM guild_members me
             JOIN guilds g ON g.id = me.guild_id
             JOIN guild_members m ON m.guild_id = g.id
             JOIN characters c ON c.id = m.character_id
             WHERE me.character_id = $1 ORDER BY m.joined_at, c.id",
        )
        .bind(character)
        .fetch_all(&mut *db)
        .await?;
        Ok(Self {
            friends,
            ignores,
            party,
            guild,
        })
    }

    pub fn with_presence(self, players: &Players) -> SocialState {
        let view = |id: Uuid, name: String| {
            let map = players.get(id).map(|p| p.map.clone());
            MemberView {
                name,
                online: map.is_some(),
                map,
            }
        };
        let group = |members: Vec<Member>| {
            let first = members.first()?;
            let names: HashMap<Uuid, &str> =
                members.iter().map(|m| (m.id, m.name.as_str())).collect();
            Some(GroupView {
                name: first.group_name.clone(),
                leader: (*names.get(&first.leader_id)?).to_owned(),
                members: members.into_iter().map(|m| view(m.id, m.name)).collect(),
            })
        };
        SocialState {
            friends: self
                .friends
                .into_iter()
                .map(|(id, name)| view(id, name))
                .collect(),
            ignores: self.ignores,
            party: group(self.party),
            guild: group(self.guild),
        }
    }
}
