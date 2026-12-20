-- Only explicit, signed-in reviews of a closed ten-minute window.
CREATE TABLE time_reviews (
    user_id uuid NOT NULL REFERENCES learning_members ON DELETE CASCADE,
    start_ms bigint NOT NULL CHECK (start_ms % 600000 = 0),
    release_digest text NOT NULL,
    predicted_ms integer NOT NULL CHECK (predicted_ms BETWEEN 0 AND 600000),
    adjustable_ms integer NOT NULL CHECK (adjustable_ms BETWEEN 0 AND least(predicted_ms,600000-predicted_ms)),
    minutes smallint NOT NULL CHECK (minutes BETWEEN 0 AND 10),
    PRIMARY KEY (user_id,start_ms)
);
CREATE INDEX time_reviews_age ON time_reviews(start_ms);

CREATE TABLE time_calibration (
    release_digest text PRIMARY KEY,
    adjustment integer NOT NULL CHECK (adjustment BETWEEN -4 AND 4),
    original_error_ms double precision NOT NULL,
    calibrated_error_ms double precision NOT NULL,
    test_windows integer NOT NULL
);

CREATE FUNCTION invalidate_time_calibration() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM time_calibration WHERE release_digest=OLD.release_digest;
    RETURN OLD;
END $$;
CREATE TRIGGER time_review_removed AFTER DELETE ON time_reviews
    FOR EACH ROW EXECUTE FUNCTION invalidate_time_calibration();
