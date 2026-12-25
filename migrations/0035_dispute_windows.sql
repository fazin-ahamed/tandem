-- SPDX-License-Identifier: AGPL-3.0-only
-- An optional, immutable sub-window of the pin. Existing requests are unchanged.
ALTER TABLE evidence_requests
    ADD COLUMN interval_from_ms bigint,
    ADD COLUMN interval_to_ms bigint,
    ADD CONSTRAINT evidence_dispute_window CHECK (
        (interval_from_ms IS NULL AND interval_to_ms IS NULL) OR
        (interval_from_ms IS NOT NULL AND interval_to_ms IS NOT NULL
         AND interval_from_ms < interval_to_ms AND purpose = 'dispute'
         AND extra = ARRAY['intervals']::text[])
    );
CREATE UNIQUE INDEX evidence_one_dispute_window ON evidence_requests (grant_id, measurement_id)
    WHERE interval_from_ms IS NOT NULL;
