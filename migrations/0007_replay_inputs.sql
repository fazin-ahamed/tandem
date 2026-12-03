ALTER TABLE ledgers
    ADD COLUMN input_digest text CHECK (input_digest ~ '^sha256:[0-9a-f]{64}$');

ALTER TABLE current_ledgers
    ADD COLUMN input_digest text CHECK (input_digest ~ '^sha256:[0-9a-f]{64}$'),
    ADD COLUMN input_cutoff_ms bigint,
    ADD CONSTRAINT current_ledgers_input_identity CHECK (
        (input_digest IS NULL) = (input_cutoff_ms IS NULL)
    );
