-- SPDX-License-Identifier: AGPL-3.0-only
-- The worker snapshots seq and may only clear that same generation. Later inputs
-- bump seq without moving the original due_at. NOTIFY, like the write, is only
-- visible on commit. These functions use the invoking role's existing rights.
CREATE FUNCTION tandem_queue_recount(p_user uuid, p_after_ms bigint, p_notify boolean)
RETURNS void LANGUAGE plpgsql SECURITY INVOKER AS $$
BEGIN
    INSERT INTO dirty_users (user_id, due_at)
    VALUES (p_user, now() + p_after_ms * interval '1 millisecond')
    ON CONFLICT (user_id) DO UPDATE SET seq = dirty_users.seq + 1;
    IF p_notify THEN
        PERFORM pg_notify('tandem_revision', p_user::text);
    END IF;
END
$$;

-- The recorder has already checked ownership, locked the device and selected
-- the exact rows to store. Keep the event INSERT and recount wake as separate
-- server-side statements: the AFTER STATEMENT evidence-revision trigger must
-- finish *before* the dirty row is touched, in the same order as earlier builds.
-- A NULL delay means store without queueing (a compatibility-only conflict).
CREATE FUNCTION tandem_append_event_batch(
    p_user uuid, p_device uuid, p_channel text,
    p_ids uuid[], p_digests bytea[], p_times bigint[], p_projects uuid[],
    p_sources text[], p_kinds text[], p_envelopes jsonb[],
    p_after_ms bigint, p_notify boolean
) RETURNS void LANGUAGE plpgsql SECURITY INVOKER AS $$
BEGIN
    INSERT INTO events (user_id, device_id, event_id, digest, occurred_at_ms,
                        project_id, source_id, event_type, envelope, ingest_channel, observer_root)
    SELECT p_user, p_device, t.event_id, t.digest, t.occurred_at_ms,
           t.project_id, t.source_id, t.event_type, t.envelope, p_channel, p_device
    FROM unnest(p_ids, p_digests, p_times, p_projects, p_sources, p_kinds, p_envelopes)
        AS t(event_id, digest, occurred_at_ms, project_id, source_id, event_type, envelope);
    IF p_after_ms IS NOT NULL AND FOUND THEN
        PERFORM tandem_queue_recount(p_user, p_after_ms, p_notify);
    END IF;
END
$$;
