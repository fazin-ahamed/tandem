-- SPDX-License-Identifier: AGPL-3.0-only
-- Retention marks only a surviving variant. No body, digest or identifier
-- outlives its original retention period. An explicit correction that removes
-- a bad variant is different from age-based deletion. No historical rewrite.
ALTER TABLE events ADD COLUMN retired_conflict boolean NOT NULL DEFAULT false;

-- Full calculation needs both existing variants to report an identity conflict.
CREATE VIEW tandem_replay_events AS SELECT * FROM events WHERE NOT retired_conflict;

-- Partial evidence reads cannot assume both copies occur in that projection.
-- The primary key starts with (device_id,event_id). Keep ambiguous observations
-- as negative context barriers when looking for adjacent interactions.
CREATE VIEW tandem_event_status AS
SELECT e.*, (e.retired_conflict OR EXISTS (
    SELECT 1 FROM events other WHERE other.device_id=e.device_id
        AND other.event_id=e.event_id AND other.digest<>e.digest
)) AS disputed FROM events e;

CREATE VIEW tandem_uncontested_events AS
SELECT * FROM tandem_event_status WHERE NOT disputed;
