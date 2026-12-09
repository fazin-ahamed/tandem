-- SPDX-License-Identifier: AGPL-3.0-only
-- Credit that counts for part of an interval. A model's estimate that half of an hour was work is stored as that
-- hour at 500000 parts per million, never as a full half hour at its start, so any range inside it reads its share.

ALTER TABLE credit_chunk_spans
    ADD COLUMN weight_ppm integer NOT NULL DEFAULT 1000000 CHECK (weight_ppm > 0 AND weight_ppm <= 1000000);

CREATE OR REPLACE VIEW credit_spans AS
SELECT c.user_id, c.policy_id, l.revision, s.project_id, s.span, s.kind, s.reason, s.weight_ppm
FROM ledgers l
JOIN credit_chunks c ON c.user_id = l.user_id AND c.policy_id = l.policy_id
    AND c.from_revision <= l.revision AND (c.to_revision IS NULL OR c.to_revision > l.revision)
JOIN credit_chunk_spans s ON s.user_id = c.user_id AND s.policy_id = c.policy_id
    AND s.day = c.day AND s.from_revision = c.from_revision;

-- The credit of `span` inside `within`: the floored running total at the end of the overlap less the one at its
-- start, so the parts of a span add back to the whole exactly. The same rule as `tandem_engine::share_ms`.
CREATE FUNCTION credit_ms(span int8range, weight_ppm integer, within int8range) RETURNS bigint
    LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE WHEN span && within THEN
        (upper(span * within) - lower(span)) * weight_ppm / 1000000
            - (lower(span * within) - lower(span)) * weight_ppm / 1000000
    ELSE 0 END
$$;
