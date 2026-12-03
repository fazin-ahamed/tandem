ALTER TABLE events
    ADD COLUMN ingest_channel text,
    ADD COLUMN observer_root uuid,
    ADD CONSTRAINT events_provenance CHECK (
        (ingest_channel IS NULL AND observer_root IS NULL)
        OR (
            ingest_channel IS NOT NULL AND observer_root IS NOT NULL
            AND ingest_channel IN ('device_key', 'wakatime_compat')
            AND observer_root = device_id
        )
    );
