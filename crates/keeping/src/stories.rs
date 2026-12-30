//! The quests of a character and what stories remember of it, and the rows they
//! are stored in. The owning core writes them with every save; the keeper does
//! when an exchange changes them together with items and gold.

use gamedata::ids::InvalidId;
use protocol::StoryId;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Row};
use story::{NodeId, Phase, Quest, VarId, Who};
use uuid::Uuid;

/// The quests of a character, and what stories remember of it. Ascending by
/// id. A variable or regard that is not here is 0.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StoredStories {
    pub quests: Vec<(StoryId, Quest)>,
    pub vars: Vec<(StoryId, VarId, i32)>,
    /// What people and NPCs think of the character.
    pub regards: Vec<(Who, i32)>,
}

impl StoredStories {
    pub fn is_empty(&self) -> bool {
        self.quests.is_empty() && self.vars.is_empty() && self.regards.is_empty()
    }
}

/// Experience and [`StoredStories`] at one moment, to be written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// Each state that a core wants to write gets the next number. It is
    /// written only over one with a lower number.
    pub rev: i64,
    pub level: u8,
    pub xp: u64,
    /// None: there are none, and never were.
    pub stories: Option<StoredStories>,
}

/// `character_regards.who_kind`.
const PERSON: i16 = 1;
const NPC: i16 = 2;

/// Makes the stored quests, variables and regards exactly these.
pub async fn write(
    tx: &mut PgConnection,
    character: Uuid,
    stories: &StoredStories,
) -> Result<(), sqlx::Error> {
    let (mut ids, mut phases, mut stages, mut counts) = (vec![], vec![], vec![], vec![]);
    let mut deadlines = vec![];
    for (id, quest) in &stories.quests {
        let Some(phase) = phase_number(quest.phase) else {
            continue;
        };
        ids.push(i32::from(*id));
        phases.push(phase);
        stages.push(quest.stage.map(|stage| i32::from(stage.0)));
        let deadline = quest.deadline.filter(|_| quest.stage.is_some());
        deadlines.push(deadline.map(|at| i64::try_from(at).unwrap_or(i64::MAX)));
        // An array of arrays of different lengths does not exist in SQL, so
        // each goes as the text of one.
        let numbers: Vec<String> = quest.counts.iter().map(u16::to_string).collect();
        counts.push(format!("{{{}}}", numbers.join(",")));
    }
    sqlx::query("DELETE FROM character_quests WHERE character_id = $1 AND story_id <> ALL ($2)")
        .bind(character)
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO character_quests AS q (character_id, story_id, phase, stage, counts, deadline)
         SELECT $1, story_id, phase, stage, counts::INTEGER[], deadline
         FROM UNNEST($2::INTEGER[], $3::SMALLINT[], $4::INTEGER[], $5::TEXT[], $6::BIGINT[])
              AS new (story_id, phase, stage, counts, deadline)
         ON CONFLICT (character_id, story_id) DO UPDATE
         SET phase = excluded.phase, stage = excluded.stage, counts = excluded.counts,
             deadline = excluded.deadline, updated_at = now()
         WHERE (q.phase, q.stage, q.counts, q.deadline) IS DISTINCT FROM
               (excluded.phase, excluded.stage, excluded.counts, excluded.deadline)",
    )
    .bind(character)
    .bind(&ids)
    .bind(&phases)
    .bind(&stages)
    .bind(&counts)
    .bind(&deadlines)
    .execute(&mut *tx)
    .await?;

    let (mut ids, mut vars, mut values) = (vec![], vec![], vec![]);
    for (story, var, value) in &stories.vars {
        ids.push(i32::from(*story));
        vars.push(i32::from(var.0));
        values.push(*value);
    }
    // Variables are only ever set, never forgotten.
    sqlx::query(
        "INSERT INTO character_story_vars AS v (character_id, story_id, var_id, value)
         SELECT $1, story_id, var_id, value
         FROM UNNEST($2::INTEGER[], $3::INTEGER[], $4::INTEGER[]) AS new (story_id, var_id, value)
         ON CONFLICT (character_id, story_id, var_id) DO UPDATE
         SET value = excluded.value WHERE v.value <> excluded.value",
    )
    .bind(character)
    .bind(&ids)
    .bind(&vars)
    .bind(&values)
    .execute(&mut *tx)
    .await?;

    let (mut kinds, mut ids, mut values) = (vec![], vec![], vec![]);
    for (who, value) in &stories.regards {
        let (kind, id) = match who {
            Who::Person(id) => (PERSON, i32::from(*id)),
            Who::Npc(id) => (NPC, i32::from(*id)),
        };
        kinds.push(kind);
        ids.push(id);
        values.push(*value);
    }
    // The same: what has become 0 again stays as 0.
    sqlx::query(
        "INSERT INTO character_regards AS r (character_id, who_kind, who_id, value)
         SELECT $1, who_kind, who_id, value
         FROM UNNEST($2::SMALLINT[], $3::INTEGER[], $4::INTEGER[]) AS new (who_kind, who_id, value)
         ON CONFLICT (character_id, who_kind, who_id) DO UPDATE
         SET value = excluded.value WHERE r.value <> excluded.value",
    )
    .bind(character)
    .bind(&kinds)
    .bind(&ids)
    .bind(&values)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub async fn select(
    tx: &mut PgConnection,
    character: Uuid,
) -> Result<StoredStories, sqlx::Error> {
    let quests = sqlx::query(
        "SELECT story_id, phase, stage, counts, deadline FROM character_quests
         WHERE character_id = $1 ORDER BY story_id",
    )
    .bind(character)
    .fetch_all(&mut *tx)
    .await?;
    let vars = sqlx::query(
        "SELECT story_id, var_id, value FROM character_story_vars
         WHERE character_id = $1 ORDER BY story_id, var_id",
    )
    .bind(character)
    .fetch_all(&mut *tx)
    .await?;
    let regards = sqlx::query(
        "SELECT who_kind, who_id, value FROM character_regards
         WHERE character_id = $1 ORDER BY who_kind, who_id",
    )
    .bind(character)
    .fetch_all(&mut *tx)
    .await?;
    let quest = |row: &sqlx::postgres::PgRow| {
        let phase: i16 = row.try_get("phase")?;
        let stage: Option<i32> = row.try_get("stage")?;
        let counts: Vec<i32> = row.try_get("counts")?;
        let deadline: Option<i64> = row.try_get("deadline")?;
        let quest = Quest {
            phase: match phase {
                1 => Phase::Active,
                2 => Phase::Done,
                3 => Phase::Failed,
                _ => return Err(out_of_range("phase")),
            },
            stage: stage.map(small).transpose()?.map(NodeId),
            counts: counts.into_iter().map(small).collect::<Result<_, _>>()?,
            deadline: deadline
                .map(u64::try_from)
                .transpose()
                .map_err(|_| out_of_range("deadline"))?,
        };
        Ok((stored_id(row.try_get("story_id")?)?, quest))
    };
    let var = |row: &sqlx::postgres::PgRow| {
        let var = VarId(small(row.try_get("var_id")?)?);
        let story = stored_id(row.try_get("story_id")?)?;
        Ok((story, var, row.try_get("value")?))
    };
    let regard = |row: &sqlx::postgres::PgRow| {
        let who = match row.try_get::<i16, _>("who_kind")? {
            PERSON => Who::Person(stored_id(row.try_get("who_id")?)?),
            NPC => Who::Npc(stored_id(row.try_get("who_id")?)?),
            _ => return Err(out_of_range("kind of person")),
        };
        Ok((who, row.try_get::<i16, _>("value")?.into()))
    };
    Ok(StoredStories {
        quests: quests
            .iter()
            .map(quest)
            .collect::<Result<_, sqlx::Error>>()?,
        vars: vars.iter().map(var).collect::<Result<_, sqlx::Error>>()?,
        regards: regards
            .iter()
            .map(regard)
            .collect::<Result<_, sqlx::Error>>()?,
    })
}

/// `character_quests.phase`. None: there is no row.
fn phase_number(phase: Phase) -> Option<i16> {
    match phase {
        Phase::None => None,
        Phase::Active => Some(1),
        Phase::Done => Some(2),
        Phase::Failed => Some(3),
    }
}

fn small(number: i32) -> Result<u16, sqlx::Error> {
    u16::try_from(number).map_err(|_| out_of_range("number"))
}

/// The tables have a CHECK for this.
fn out_of_range(what: &str) -> sqlx::Error {
    sqlx::Error::Decode(format!("a stored {what} is out of range").into())
}

/// An id from the database. The tables have a CHECK, so a wrong one never
/// gets there; if it did, the character could not be loaded.
pub fn stored_id<I: TryFrom<i32, Error = InvalidId>>(number: i32) -> Result<I, sqlx::Error> {
    I::try_from(number).map_err(|e| sqlx::Error::Decode(e.to_string().into()))
}
