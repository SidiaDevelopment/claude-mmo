-- The keeper: the one service that writes items, characters.gold, item_audit
-- and gold_audit (docs/architecture.md, section 5).

-- Requests of the last minutes that have changed something, written in the same
-- transaction as what they changed. A request that is repeated, for example
-- because the keeper was restarted before it could answer, is not done twice.
-- The keeper deletes old rows while it runs.
CREATE TABLE keeper_requests (
    id  UUID PRIMARY KEY,
    at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX keeper_requests_at_idx ON keeper_requests (at);

-- Which keeper writes: one row. A keeper that lost its connection finds out
-- here whether another one has written since, and what it has in memory is
-- outdated.
CREATE TABLE keeper_reign (
    one   BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (one),
    boot  UUID NOT NULL,
    since TIMESTAMPTZ NOT NULL DEFAULT now()
);
