-- Numbers identify everything (docs/decisions.md, decision 21): items and
-- maps are stored by the ids of data/items.toml and data/maps/*.toml, no
-- longer by their text keys.
--
--   items.template_key       TEXT  ->  items.template_id       INTEGER
--   item_audit.template_key  TEXT  ->  item_audit.template_id  INTEGER
--   characters.map_key       TEXT  ->  characters.map_id       INTEGER
--
-- The columns are converted in place: no row is inserted, updated or deleted,
-- and the append-only triggers of item_audit stay on all the time. If any row
-- has a key that is not in the lists below, the migration stops with an
-- exception that names it, and everything stays as it was.

-- The ids as they were when this migration was written. They never change.
CREATE TEMPORARY TABLE item_ids (key TEXT PRIMARY KEY, id INTEGER NOT NULL UNIQUE) ON COMMIT DROP;
INSERT INTO item_ids (key, id) VALUES
    ('rusty_sword', 1),
    ('iron_sword', 2),
    ('bandit_saber', 3),
    ('wolf_fang_blade', 4),
    ('leather_cap', 5),
    ('iron_helm', 6),
    ('leather_vest', 7),
    ('chain_mail', 8),
    ('copper_ring', 9),
    ('ruby_ring', 10),
    ('health_potion', 11),
    ('mana_potion', 12),
    ('wolf_pelt', 13),
    ('boar_tusk', 14),
    ('stolen_coin_purse', 15);

CREATE TEMPORARY TABLE map_ids (key TEXT PRIMARY KEY, id INTEGER NOT NULL UNIQUE) ON COMMIT DROP;
INSERT INTO map_ids (key, id) VALUES
    ('town', 1),
    ('meadow', 2);

-- Nothing may be written between the check below and the conversion.
LOCK TABLE characters, items, item_audit IN ACCESS EXCLUSIVE MODE;

DO $$
DECLARE
    unknown TEXT;
BEGIN
    SELECT string_agg(format('%s %L (%s rows)', place, key, amount), ', ' ORDER BY place, key)
    INTO unknown
    FROM (
        SELECT 'items.template_key' AS place, template_key AS key, COUNT(*) AS amount
        FROM items WHERE template_key NOT IN (SELECT key FROM item_ids) GROUP BY template_key
        UNION ALL
        SELECT 'item_audit.template_key', template_key, COUNT(*)
        FROM item_audit WHERE template_key NOT IN (SELECT key FROM item_ids) GROUP BY template_key
        UNION ALL
        SELECT 'characters.map_key', map_key, COUNT(*)
        FROM characters WHERE map_key NOT IN (SELECT key FROM map_ids) GROUP BY map_key
    ) without_id;
    IF unknown IS NOT NULL THEN
        RAISE EXCEPTION 'these keys have no id in 0003_numeric_ids.sql: %', unknown;
    END IF;
END;
$$;

-- USING takes no subquery, but it takes a function. A key without an id gives
-- NULL, which the NOT NULL of the columns refuses as well.
CREATE FUNCTION pg_temp.item_id_of(wanted TEXT) RETURNS INTEGER LANGUAGE sql STABLE AS
    'SELECT id FROM pg_temp.item_ids WHERE key = wanted';
CREATE FUNCTION pg_temp.map_id_of(wanted TEXT) RETURNS INTEGER LANGUAGE sql STABLE AS
    'SELECT id FROM pg_temp.map_ids WHERE key = wanted';

-- The only thing that depends on the columns; it is created again below.
DROP VIEW item_audit_mismatches;

ALTER TABLE items ALTER COLUMN template_key TYPE INTEGER USING pg_temp.item_id_of(template_key);
ALTER TABLE items RENAME COLUMN template_key TO template_id;
ALTER TABLE items ADD CONSTRAINT items_template_id CHECK (template_id BETWEEN 1 AND 65535);

ALTER TABLE item_audit ALTER COLUMN template_key TYPE INTEGER USING pg_temp.item_id_of(template_key);
ALTER TABLE item_audit RENAME COLUMN template_key TO template_id;
ALTER TABLE item_audit ADD CONSTRAINT item_audit_template_id CHECK (template_id BETWEEN 1 AND 65535);

ALTER TABLE characters ALTER COLUMN map_key TYPE INTEGER USING pg_temp.map_id_of(map_key);
ALTER TABLE characters RENAME COLUMN map_key TO map_id;
ALTER TABLE characters ADD CONSTRAINT characters_map_id CHECK (map_id BETWEEN 1 AND 65535);

DROP FUNCTION pg_temp.item_id_of(TEXT);
DROP FUNCTION pg_temp.map_id_of(TEXT);

-- Must always be empty: items whose row and audit trail differ. As in
-- 0002_phase2.sql, with template_id.
CREATE VIEW item_audit_mismatches AS
WITH last AS (
    SELECT DISTINCT ON (item_id)
           item_id, action, template_id, character_id, to_location, to_slot, quantity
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
   OR i.template_id <> a.template_id
   OR i.quantity <> a.quantity;
