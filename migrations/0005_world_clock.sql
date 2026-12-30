-- The clock that all cores of a map share.
--
-- Cores that run areas of the same map must count the same ticks. World chooses the time of
-- tick 0 once and hands it to every core, also after a restart of world or of a core.
CREATE TABLE world_clock (
    only_row           BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (only_row),
    tick_zero_unix_ms  BIGINT NOT NULL CHECK (tick_zero_unix_ms > 0)
);
