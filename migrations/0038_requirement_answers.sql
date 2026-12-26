-- SPDX-License-Identifier: AGPL-3.0-only
-- The question is fixed before approval. It never widens an interval grant.
ALTER TABLE evidence_requests
    ADD COLUMN required_direct_ms bigint,
    DROP CONSTRAINT evidence_requests_extra_check,
    ADD CONSTRAINT evidence_requests_extra_check CHECK (
        (required_direct_ms IS NULL AND cardinality(extra) <= 3
         AND extra <@ ARRAY['intervals', 'devices', 'findings']::text[])
        OR (required_direct_ms IS NOT NULL AND required_direct_ms > 0
            AND purpose = 'verification' AND extra = ARRAY['answer']::text[]
            AND interval_from_ms IS NULL AND interval_to_ms IS NULL)
    );
CREATE UNIQUE INDEX evidence_one_question ON evidence_requests (grant_id, measurement_id)
    WHERE required_direct_ms IS NOT NULL;
