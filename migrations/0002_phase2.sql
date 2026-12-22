-- Phase 2: progression, gold, stacks, more equipment slots, trades, social.
-- Table ownership is documented in docs/architecture.md.

-- ------------------------------------------------- characters (core) -------
-- level, xp and mana are simulation state: saved with position and health
-- (periodically, on logout, transfer and shutdown), fenced by owner_epoch.
-- gold is NOT: it only changes inside audited transactions, like items.
ALTER TABLE characters
    ADD COLUMN level INTEGER NOT NULL DEFAULT 1,
    ADD COLUMN xp    BIGINT  NOT NULL DEFAULT 0,   -- total experience ever gained
    ADD COLUMN mana  INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN gold  BIGINT  NOT NULL DEFAULT 0,
    ADD CONSTRAINT characters_level_min CHECK (level >= 1),
    ADD CONSTRAINT characters_xp_nonneg CHECK (xp >= 0),
    ADD CONSTRAINT characters_mana_nonneg CHECK (mana >= 0),
    ADD CONSTRAINT characters_gold_nonneg CHECK (gold >= 0);

-- ------------------------------------------------------- items (core) ------
ALTER TABLE items
    ADD COLUMN quantity INTEGER NOT NULL DEFAULT 1,
    ADD CONSTRAINT items_quantity_positive CHECK (quantity >= 1),
    DROP CONSTRAINT items_location_slot,
    -- equipment slots: 0 weapon, 1 head, 2 chest, 3 ring
    ADD CONSTRAINT items_location_slot CHECK (
        (location = 'bag' AND slot BETWEEN 0 AND 29)
        OR (location = 'equipped' AND slot BETWEEN 0 AND 3)
    ),
    -- Items bought in a shop or split off are not created from a loot drop.
    ALTER COLUMN minted_from DROP NOT NULL;

-- New audit columns. (Adding columns does not fire the append-only triggers.)
--   quantity           units in the stack after the action (for 'destroy':
--                      the units that were destroyed)
--   from_character_id  previous owner when ownership changed (trade);
--                      NULL when the owner did not change
--   op_id              groups every row written by one operation (a trade,
--                      a purchase, a merge of two stacks)
-- New action 'adjust': the quantity of a stack changed in place (a potion
-- was used, units were bought into / sold from / merged into the stack).
-- reason values now also include: 'use', 'merge', 'shop_buy', 'shop_sell',
-- 'trade'.
ALTER TABLE item_audit
    ADD COLUMN quantity INTEGER NOT NULL DEFAULT 1,
    ADD COLUMN from_character_id UUID,
    ADD COLUMN op_id UUID,
    ADD CONSTRAINT item_audit_quantity_positive CHECK (quantity >= 1),
    DROP CONSTRAINT item_audit_action,
    ADD CONSTRAINT item_audit_action CHECK (action IN ('mint', 'move', 'adjust', 'destroy')),
    DROP CONSTRAINT item_audit_shape,
    ADD CONSTRAINT item_audit_shape CHECK (
        (action = 'mint'    AND from_location IS NULL AND from_slot IS NULL AND to_location IS NOT NULL AND to_slot IS NOT NULL)
     OR (action IN ('move', 'adjust')
                            AND from_location IS NOT NULL AND from_slot IS NOT NULL AND to_location IS NOT NULL AND to_slot IS NOT NULL)
     OR (action = 'destroy' AND from_location IS NOT NULL AND from_slot IS NOT NULL AND to_location IS NULL AND to_slot IS NULL)
    ),
    -- 'adjust' never moves the item.
    ADD CONSTRAINT item_audit_adjust_in_place CHECK (
        action <> 'adjust' OR (from_location = to_location AND from_slot = to_slot AND from_character_id IS NULL)
    );
CREATE INDEX item_audit_op_idx ON item_audit (op_id) WHERE op_id IS NOT NULL;

CREATE OR REPLACE VIEW item_audit_mismatches AS
WITH last AS (
    SELECT DISTINCT ON (item_id)
           item_id, action, template_key, character_id, to_location, to_slot, quantity
    FROM item_audit
    ORDER BY item_id, seq DESC
), alive AS (
    SELECT * FROM last WHERE action <> 'destroy'
)
SELECT COALESCE(i.id, a.item_id) AS item_id,
       CASE WHEN a.item_id IS NULL THEN 'item row without a live audit trail'
            WHEN i.id IS NULL THEN 'audit says the item exists but it has no row'
            ELSE 'item row differs from the last audit entry'
       END AS problem
FROM items i
FULL OUTER JOIN alive a ON a.item_id = i.id
WHERE i.id IS NULL
   OR a.item_id IS NULL
   OR i.owner_character_id <> a.character_id
   OR i.location <> a.to_location
   OR i.slot <> a.to_slot
   OR i.template_key <> a.template_key
   OR i.quantity <> a.quantity;

CREATE OR REPLACE VIEW item_audit_chain_breaks AS
SELECT seq, item_id, action
FROM (
    SELECT seq, item_id, action, character_id, from_character_id, from_location, from_slot,
           LAG(action)       OVER w AS prev_action,
           LAG(character_id) OVER w AS prev_character,
           LAG(to_location)  OVER w AS prev_location,
           LAG(to_slot)      OVER w AS prev_slot
    FROM item_audit
    WINDOW w AS (PARTITION BY item_id ORDER BY seq)
) t
WHERE (action = 'mint' AND prev_action IS NOT NULL)
   OR (action <> 'mint' AND (
          prev_action IS NULL
       OR prev_action = 'destroy'
       -- the owner before this action must be the owner after the previous one
       OR COALESCE(from_character_id, character_id) <> prev_character
       OR from_location IS DISTINCT FROM prev_location
       OR from_slot IS DISTINCT FROM prev_slot));

-- -------------------------------------------------------- gold (core) ------
-- Every change of characters.gold is one row here, written in the same
-- transaction. Append-only.
CREATE TABLE gold_audit (
    seq            BIGSERIAL PRIMARY KEY,
    at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    character_id   UUID NOT NULL,
    delta          BIGINT NOT NULL,
    balance_after  BIGINT NOT NULL,
    reason         TEXT NOT NULL,     -- 'loot' | 'shop_buy' | 'shop_sell' | 'trade'
    op_id          UUID,              -- shared with the item_audit rows of the same operation
    counterparty   UUID,              -- the other character, for 'trade'
    core_id        TEXT NOT NULL,
    owner_epoch    BIGINT NOT NULL,
    CONSTRAINT gold_audit_delta_nonzero CHECK (delta <> 0),
    CONSTRAINT gold_audit_balance_nonneg CHECK (balance_after >= 0)
);
CREATE INDEX gold_audit_character_idx ON gold_audit (character_id, seq);
CREATE INDEX gold_audit_op_idx ON gold_audit (op_id) WHERE op_id IS NOT NULL;

CREATE FUNCTION gold_audit_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'gold_audit is append-only';
END;
$$;
CREATE TRIGGER gold_audit_no_update BEFORE UPDATE OR DELETE ON gold_audit
    FOR EACH ROW EXECUTE FUNCTION gold_audit_append_only();
CREATE TRIGGER gold_audit_no_truncate BEFORE TRUNCATE ON gold_audit
    FOR EACH STATEMENT EXECUTE FUNCTION gold_audit_append_only();

-- Must always be empty: characters whose gold is not the sum of their audit
-- rows, or whose last audited balance differs from their gold.
CREATE VIEW gold_audit_mismatches AS
SELECT c.id AS character_id, c.gold, COALESCE(s.total, 0) AS audited_total, l.balance_after AS last_balance
FROM characters c
LEFT JOIN (SELECT character_id, SUM(delta) AS total FROM gold_audit GROUP BY character_id) s
       ON s.character_id = c.id
LEFT JOIN (SELECT DISTINCT ON (character_id) character_id, balance_after
           FROM gold_audit ORDER BY character_id, seq DESC) l
       ON l.character_id = c.id
WHERE c.gold <> COALESCE(s.total, 0)
   OR c.gold <> COALESCE(l.balance_after, 0);

-- Must always be empty: trades in which gold appeared or vanished.
CREATE VIEW gold_audit_unbalanced_trades AS
SELECT op_id, SUM(delta) AS net
FROM gold_audit
WHERE reason = 'trade'
GROUP BY op_id
HAVING SUM(delta) <> 0 OR op_id IS NULL;

-- ------------------------------------------------------------ social -------
-- Owned by the social service. It reads characters (id, name) to resolve
-- names but never writes that table.
CREATE TABLE friends (
    character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    friend_id     UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (character_id, friend_id),
    CONSTRAINT friends_not_self CHECK (character_id <> friend_id)
);

CREATE TABLE ignores (
    character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    ignored_id    UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (character_id, ignored_id),
    CONSTRAINT ignores_not_self CHECK (character_id <> ignored_id)
);
CREATE INDEX ignores_ignored_idx ON ignores (ignored_id);

CREATE TABLE parties (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    leader_id   UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE party_members (
    party_id      UUID NOT NULL REFERENCES parties(id) ON DELETE CASCADE,
    character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    joined_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (party_id, character_id),
    -- a character is in at most one party
    CONSTRAINT party_members_one_party UNIQUE (character_id)
);

CREATE TABLE guilds (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name        TEXT NOT NULL,
    name_lower  TEXT GENERATED ALWAYS AS (lower(name)) STORED,
    leader_id   UUID NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT guilds_name_unique UNIQUE (name_lower),
    CONSTRAINT guilds_name_len CHECK (char_length(name) BETWEEN 3 AND 20)
);
CREATE TABLE guild_members (
    guild_id      UUID NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    joined_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (guild_id, character_id),
    -- a character is in at most one guild
    CONSTRAINT guild_members_one_guild UNIQUE (character_id)
);
