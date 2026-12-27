-- NULL keeps legacy pins on their original support rule. No timestamps or
-- device ids are exposed to the grantee through this field.
ALTER TABLE measurements ADD COLUMN supported_direct_ms bigint
    CHECK (supported_direct_ms >= 0 AND supported_direct_ms <= to_ms - from_ms);
ALTER TABLE evidence_requests ADD COLUMN time_sampling boolean NOT NULL DEFAULT false;
