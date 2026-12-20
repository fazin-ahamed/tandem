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

-- The hourly fit covers every release. A removal refits just the affected releases
-- before commit, so no stale estimate or temporary gap is visible.
CREATE FUNCTION fit_time_calibration(affected text[]) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(893231075);
    DELETE FROM time_calibration WHERE affected IS NULL OR release_digest=ANY(affected);
    WITH recent AS (
        SELECT *,row_number() OVER(PARTITION BY release_digest,user_id ORDER BY start_ms DESC) n FROM time_reviews
        WHERE affected IS NULL OR release_digest=ANY(affected)
    ), members AS (
        SELECT release_digest,user_id,k,avg(abs(predicted_ms + adjustable_ms*k/4 - minutes*60000)) err,count(*) windows
        FROM recent CROSS JOIN generate_series(-4,4) k WHERE n<=24 GROUP BY release_digest,user_id,k
    ), scores AS (
        SELECT release_digest,k,least(get_byte(uuid_send(user_id),0)%4,2) cohort,
            avg(err) mae,sum(windows)::int windows
        FROM members GROUP BY release_digest,k,cohort HAVING count(*)>=10
    ), chosen AS (
        SELECT DISTINCT ON(release_digest) release_digest,k FROM scores WHERE cohort=2 AND windows>=30 ORDER BY release_digest,mae,abs(k),k
    )
    INSERT INTO time_calibration
    SELECT c.release_digest,c.k,t0.mae,t.mae,t.windows FROM chosen c
    JOIN scores v ON v.release_digest=c.release_digest AND v.k=c.k AND v.cohort=1
    JOIN scores v0 ON v0.release_digest=c.release_digest AND v0.k=0 AND v0.cohort=1
    JOIN scores t ON t.release_digest=c.release_digest AND t.k=c.k AND t.cohort=0
    JOIN scores t0 ON t0.release_digest=c.release_digest AND t0.k=0 AND t0.cohort=0
    WHERE v.mae+5000<v0.mae AND t.mae+5000<t0.mae AND v.windows>=30 AND t.windows>=30;
END $$;

CREATE FUNCTION refit_removed_reviews() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT FROM removed) THEN
        PERFORM fit_time_calibration(ARRAY(SELECT DISTINCT release_digest FROM removed));
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER time_review_removed AFTER DELETE ON time_reviews
    REFERENCING OLD TABLE AS removed FOR EACH STATEMENT EXECUTE FUNCTION refit_removed_reviews();
