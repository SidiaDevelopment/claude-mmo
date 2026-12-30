-- "Stay logged in" (docs/architecture.md, section 9): one row per computer on
-- which a player stays logged in. Only a SHA-256 hash of the key is stored.
-- Written by login. Whatever changes a password must delete the account's rows.
CREATE TABLE login_keys (
    key_hash    BYTEA PRIMARY KEY,
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    expires_at  TIMESTAMPTZ NOT NULL            -- moves on with every use
);
CREATE INDEX login_keys_account_idx ON login_keys (account_id);
CREATE INDEX login_keys_expires_idx ON login_keys (expires_at);
