-- SPDX-License-Identifier: AGPL-3.0-only
-- psql -X -v ON_ERROR_STOP=1 -f research/evidence-validation/retention-plan.sql
-- Scratch database only. This stripped fixture measures plan choice, not service throughput.
BEGIN;
SET LOCAL lock_timeout='2s';
CREATE TEMP TABLE events(
    user_id uuid NOT NULL, device_id uuid NOT NULL,event_id uuid NOT NULL,
    digest bytea NOT NULL, occurred_at_ms bigint NOT NULL,source_id text NOT NULL,
    PRIMARY KEY (device_id, event_id, digest)
);
CREATE INDEX events_user_time ON events(user_id,occurred_at_ms);
INSERT INTO events SELECT md5((i/1000+1)::text)::uuid,md5((i/1000+2)::text)::uuid,md5(i::text)::uuid,
 decode(md5(i::text),'hex'),i%1000,'pi' FROM generate_series(0,249999) i;
ANALYZE events;
\timing on
\ir ../../migrations/0041_conflict_retention.sql
EXPLAIN (ANALYZE,BUFFERS) SELECT max(occurred_at_ms),min(occurred_at_ms) FROM tandem_uncontested_events WHERE user_id=md5('2')::uuid;
EXPLAIN (ANALYZE,BUFFERS) SELECT source_id,max(occurred_at_ms) FROM tandem_uncontested_events WHERE user_id=md5('2')::uuid AND occurred_at_ms>=500 GROUP BY source_id;
EXPLAIN (ANALYZE,BUFFERS) SELECT count(*) FROM tandem_replay_events WHERE user_id=md5('2')::uuid AND (device_id,event_id) NOT IN (SELECT device_id,event_id FROM events WHERE user_id=md5('2')::uuid AND occurred_at_ms>1050);
ROLLBACK;
