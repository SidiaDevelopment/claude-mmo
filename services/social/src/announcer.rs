//! Tells the others when a character comes online, goes offline or changes
//! map: friends get a notice, and everyone who sees it in a list gets a
//! fresh state.

use edge_link::Hub;
use protocol::{SocialEvent, SocialNotice};
use sqlx::PgPool;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::desk::Desk;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Online,
    Offline,
    Moved,
}

pub struct Announcement {
    pub character: Uuid,
    pub name: String,
    pub presence: Presence,
}

/// Works through the announcements one after the other, so that notices about
/// a character arrive in order.
pub async fn run(
    pool: PgPool,
    hub: Hub<Desk>,
    mut announcements: mpsc::UnboundedReceiver<Announcement>,
) {
    while let Some(announcement) = announcements.recv().await {
        if let Err(e) = announce(&pool, &hub, announcement).await {
            // Whom to tell is unknown. Everybody's state is refreshed (the
            // workers keep trying); the notices are lost, and the backlog is
            // covered by the refresh as well.
            tracing::warn!("cannot announce presence: {e}");
            while announcements.try_recv().is_ok() {}
            hub.with(|_, desk| desk.refresh_all());
        }
    }
}

async fn announce(pool: &PgPool, hub: &Hub<Desk>, what: Announcement) -> sqlx::Result<()> {
    let online: Vec<Uuid> = hub.with(|players, _| players.iter().map(|p| p.character).collect());
    let listed_by: Vec<Uuid> = sqlx::query_scalar(
        "SELECT character_id FROM friends WHERE friend_id = $1 AND character_id = ANY($2)",
    )
    .bind(what.character)
    .bind(online)
    .fetch_all(pool)
    .await?;
    let mates: Vec<Uuid> = sqlx::query_scalar(
        "SELECT m.character_id FROM party_members me
         JOIN party_members m ON m.party_id = me.party_id WHERE me.character_id = $1
         UNION
         SELECT m.character_id FROM guild_members me
         JOIN guild_members m ON m.guild_id = me.guild_id WHERE me.character_id = $1",
    )
    .bind(what.character)
    .fetch_all(pool)
    .await?;

    let name = what.name;
    let notice = match what.presence {
        Presence::Online => Some(SocialNotice::FriendOnline { name }),
        Presence::Offline => Some(SocialNotice::FriendOffline { name }),
        Presence::Moved => None,
    };
    hub.with(|players, desk| {
        if let Some(notice) = notice {
            players.send_all(listed_by.iter().copied(), &SocialEvent::Notice(notice));
        }
        for character in listed_by.into_iter().chain(mates) {
            desk.refresh(character);
        }
    });
    Ok(())
}
