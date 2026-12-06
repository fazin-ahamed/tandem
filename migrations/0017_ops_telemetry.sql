-- The operator health page asks how much arrived recently and when the last event landed. Every other read of
-- events is per member and uses events_user_time, so this arrival-time index exists only for that page: without
-- it, a page meant to be refreshed answers each question by scanning the largest table in the database.
CREATE INDEX events_received_at ON events (received_at DESC);
