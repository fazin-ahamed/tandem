-- SPDX-License-Identifier: AGPL-3.0-only
-- A recount rewrites every span of a chunk that changed. A day of work is dozens of spans, so chunks now cover an
-- hour. The column keeps its name: it is the start of the chunk. Day chunks already stored stay readable and are
-- replaced by hour chunks the next time that member is counted.
ALTER TABLE credit_chunks DROP CONSTRAINT credit_chunks_day_check;
ALTER TABLE credit_chunks ADD CONSTRAINT credit_chunks_day_check CHECK (day % 3600000 = 0);

-- When the member last opened their experimental figures. The stored experiment is only kept up to date for
-- members who look at it.
ALTER TABLE users ADD COLUMN experiments_seen_at timestamptz;
