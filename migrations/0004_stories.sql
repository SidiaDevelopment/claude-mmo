-- Quests and what stories remember of a character (docs/story-graphs.md).
--
-- All three tables are state of the character like its experience: written by the
-- owning core in the transaction that is fenced by characters.owner_epoch.

-- ---------------------------------------------------------- characters ----
-- Counts the states of experience, quests and story variables that a core has
-- written. Such a state is written only over one with a lower number, so a
-- save that arrives late cannot undo a reward: a finished quest would become
-- active again and could be rewarded twice.
ALTER TABLE characters
    ADD COLUMN progress_rev BIGINT NOT NULL DEFAULT 0,
    ADD CONSTRAINT characters_progress_rev_nonneg CHECK (progress_rev >= 0);

-- -------------------------------------------------------------- quests ----
-- One row per quest that the character has begun at some time. No row: never.
CREATE TABLE character_quests (
    character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    story_id      INTEGER NOT NULL,             -- id in data/stories
    phase         SMALLINT NOT NULL,            -- 1 active, 2 done, 3 failed
    stage         INTEGER,                      -- node id within the story
    counts        INTEGER[] NOT NULL DEFAULT '{}', -- one per objective of the stage
    deadline      BIGINT,                       -- Unix seconds; NULL: the stage has no limit
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),

    PRIMARY KEY (character_id, story_id),
    CONSTRAINT character_quests_story_id CHECK (story_id BETWEEN 1 AND 65535),
    CONSTRAINT character_quests_phase CHECK (phase BETWEEN 1 AND 3),
    CONSTRAINT character_quests_stage CHECK (stage BETWEEN 1 AND 65535),
    -- Only an active quest is in a stage, and only a stage has objectives.
    CONSTRAINT character_quests_stage_active CHECK (phase = 1 OR stage IS NULL),
    CONSTRAINT character_quests_counts_stage CHECK (stage IS NOT NULL OR cardinality(counts) = 0),
    CONSTRAINT character_quests_deadline_stage CHECK (stage IS NOT NULL OR deadline IS NULL),
    CONSTRAINT character_quests_deadline CHECK (deadline >= 0),
    CONSTRAINT character_quests_counts CHECK (
        cardinality(counts) <= 32
        AND array_position(counts, NULL) IS NULL
        AND 0 <= ALL (counts)
        AND 65535 >= ALL (counts)
    )
);

-- ----------------------------------------------------------- variables ----
-- The `vars` of stories. No row: 0.
CREATE TABLE character_story_vars (
    character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    story_id      INTEGER NOT NULL,
    var_id        INTEGER NOT NULL,             -- id within the story
    value         INTEGER NOT NULL,

    PRIMARY KEY (character_id, story_id, var_id),
    CONSTRAINT character_story_vars_story_id CHECK (story_id BETWEEN 1 AND 65535),
    CONSTRAINT character_story_vars_var_id CHECK (var_id BETWEEN 1 AND 65535)
);

-- -------------------------------------------------------------- regard ----
-- What somebody thinks of the character. No row: 0.
CREATE TABLE character_regards (
    character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    who_kind      SMALLINT NOT NULL,            -- 1 person of a map, 2 NPC
    who_id        INTEGER NOT NULL,             -- PersonId or NpcId
    value         SMALLINT NOT NULL,

    PRIMARY KEY (character_id, who_kind, who_id),
    CONSTRAINT character_regards_who_kind CHECK (who_kind BETWEEN 1 AND 2),
    CONSTRAINT character_regards_who_id CHECK (who_id BETWEEN 1 AND 65535),
    CONSTRAINT character_regards_value CHECK (value BETWEEN -100 AND 100)
);
