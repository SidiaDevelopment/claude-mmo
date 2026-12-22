-- MVP schema. Table ownership (which service may write) is documented in
-- docs/architecture.md. Only the lead adds migrations; never edit an applied one.

-- ---------------------------------------------------------------- login ----
CREATE TABLE accounts (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    username        TEXT NOT NULL,
    username_lower  TEXT GENERATED ALWAYS AS (lower(username)) STORED,
    password_hash   TEXT NOT NULL,              -- Argon2id PHC string
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT accounts_username_unique UNIQUE (username_lower),
    CONSTRAINT accounts_username_len CHECK (char_length(username) BETWEEN 3 AND 16)
);

-- Single-use login tickets. Only a SHA-256 hash of the ticket is stored.
-- Redeeming is `DELETE ... WHERE ticket_hash = $1 AND expires_at > now() RETURNING account_id`.
CREATE TABLE session_tickets (
    ticket_hash  BYTEA PRIMARY KEY,
    account_id   UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    expires_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX session_tickets_expires_idx ON session_tickets (expires_at);

-- ---------------------------------------------------------------- world ----
CREATE TABLE characters (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id   UUID NOT NULL REFERENCES accounts(id) ON DELETE RESTRICT,
    name         TEXT NOT NULL,
    name_lower   TEXT GENERATED ALWAYS AS (lower(name)) STORED,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),

    -- Ownership. Written ONLY by world. owner_epoch increases on every
    -- change of owner_core (assign, transfer, release). A core may write the
    -- character or its items only while (owner_core, owner_epoch) match what
    -- it was admitted with.
    owner_core   TEXT,
    owner_epoch  BIGINT NOT NULL DEFAULT 0,

    -- Simulation state. Written by the owning core (fenced by owner_epoch),
    -- periodically and on logout / eviction / shutdown.
    map_key      TEXT NOT NULL,
    pos_x        REAL NOT NULL,
    pos_y        REAL NOT NULL,
    pos_z        REAL NOT NULL,
    yaw          REAL NOT NULL DEFAULT 0,
    hp           INTEGER NOT NULL,
    saved_at     TIMESTAMPTZ NOT NULL DEFAULT now(),

    CONSTRAINT characters_name_unique UNIQUE (name_lower),
    CONSTRAINT characters_name_len CHECK (char_length(name) BETWEEN 3 AND 16),
    CONSTRAINT characters_hp_nonneg CHECK (hp >= 0),
    CONSTRAINT characters_epoch_nonneg CHECK (owner_epoch >= 0)
);
CREATE INDEX characters_account_idx ON characters (account_id);
CREATE INDEX characters_owner_core_idx ON characters (owner_core) WHERE owner_core IS NOT NULL;

-- ----------------------------------------------------------------- core ----
-- Every item is one row: unique id, exactly one owner, exactly one place.
CREATE TABLE items (
    id                  UUID PRIMARY KEY,
    template_key        TEXT NOT NULL,            -- key in data/items.toml
    owner_character_id  UUID NOT NULL REFERENCES characters(id) ON DELETE RESTRICT,
    location            TEXT NOT NULL,            -- 'bag' | 'equipped'
    slot                SMALLINT NOT NULL,        -- bag index, or equipment slot (0 = weapon)
    -- What the item was created from (for loot: the id of the drop). UNIQUE
    -- makes creation idempotent: one drop can never become two items.
    minted_from         UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),

    CONSTRAINT items_minted_from_unique UNIQUE (minted_from),
    CONSTRAINT items_location_slot CHECK (
        (location = 'bag' AND slot BETWEEN 0 AND 29)
        OR (location = 'equipped' AND slot = 0)
    ),
    -- One item per place. Deferred so two items can swap inside a transaction.
    CONSTRAINT items_place_unique UNIQUE (owner_character_id, location, slot)
        DEFERRABLE INITIALLY DEFERRED
);

-- Append-only record of every item creation, movement and destruction,
-- written in the same transaction as the change to `items`.
CREATE TABLE item_audit (
    seq            BIGSERIAL PRIMARY KEY,
    at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    item_id        UUID NOT NULL,
    template_key   TEXT NOT NULL,
    action         TEXT NOT NULL,     -- 'mint' | 'move' | 'destroy'
    reason         TEXT NOT NULL,     -- 'loot' | 'equip' | 'unequip' | 'rearrange' | 'destroy'
    character_id   UUID NOT NULL,     -- owner after the action (before it, for destroy)
    from_location  TEXT,
    from_slot      SMALLINT,
    to_location    TEXT,
    to_slot        SMALLINT,
    core_id        TEXT NOT NULL,
    owner_epoch    BIGINT NOT NULL,

    CONSTRAINT item_audit_action CHECK (action IN ('mint', 'move', 'destroy')),
    CONSTRAINT item_audit_shape CHECK (
        (action = 'mint'    AND from_location IS NULL AND from_slot IS NULL AND to_location IS NOT NULL AND to_slot IS NOT NULL)
     OR (action = 'move'    AND from_location IS NOT NULL AND from_slot IS NOT NULL AND to_location IS NOT NULL AND to_slot IS NOT NULL)
     OR (action = 'destroy' AND from_location IS NOT NULL AND from_slot IS NOT NULL AND to_location IS NULL AND to_slot IS NULL)
    )
);
CREATE INDEX item_audit_item_idx ON item_audit (item_id, seq);

-- The audit table may only grow.
CREATE FUNCTION item_audit_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'item_audit is append-only';
END;
$$;
CREATE TRIGGER item_audit_no_update BEFORE UPDATE OR DELETE ON item_audit
    FOR EACH ROW EXECUTE FUNCTION item_audit_append_only();
CREATE TRIGGER item_audit_no_truncate BEFORE TRUNCATE ON item_audit
    FOR EACH STATEMENT EXECUTE FUNCTION item_audit_append_only();

-- ---------------------------------------------------------- consistency ----
-- Both views must be empty at all times. Tests and `scripts` check them.

-- Items whose current row disagrees with the last audit entry, items that
-- exist without audit, and items the audit says exist but do not.
CREATE VIEW item_audit_mismatches AS
WITH last AS (
    SELECT DISTINCT ON (item_id)
           item_id, action, template_key, character_id, to_location, to_slot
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
   OR i.template_key <> a.template_key;

-- Audit entries that do not follow from the previous entry of the same item.
CREATE VIEW item_audit_chain_breaks AS
SELECT seq, item_id, action
FROM (
    SELECT seq, item_id, action, character_id, from_location, from_slot,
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
       OR character_id <> prev_character
       OR from_location IS DISTINCT FROM prev_location
       OR from_slot IS DISTINCT FROM prev_slot));
