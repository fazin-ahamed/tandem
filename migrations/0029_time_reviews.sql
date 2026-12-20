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

-- Score each review once in the worker. Removing a review drops only its own
-- scores through the indexed foreign key, including on retention and withdrawal.
CREATE TABLE time_review_scores (
    user_id uuid NOT NULL,
    start_ms bigint NOT NULL,
    release_digest text NOT NULL,
    errors integer[] NOT NULL CHECK (cardinality(errors)=9),
    PRIMARY KEY (user_id,start_ms),
    FOREIGN KEY (user_id,start_ms) REFERENCES time_reviews ON DELETE CASCADE
);
CREATE INDEX time_scores_release ON time_review_scores(release_digest,start_ms DESC,user_id);

-- Filter by release before aggregating. Only the latest 24 scored reviews per
-- member contribute and no cached aggregate can outlive the source rows.
CREATE FUNCTION time_calibration_for(wanted text)
RETURNS TABLE(release_digest text,adjustment integer,original_error_ms float8,
              calibrated_error_ms float8,test_windows integer)
LANGUAGE sql STABLE AS $$
    WITH sample AS (
        SELECT * FROM time_review_scores WHERE release_digest=wanted
        ORDER BY start_ms DESC,user_id LIMIT 4096
    ), recent AS (
        SELECT s.*,row_number() OVER(PARTITION BY s.user_id ORDER BY s.start_ms DESC) n
        FROM sample s
    ), members AS (
        SELECT release_digest,user_id,count(*) windows,
            ARRAY[avg(errors[1]),avg(errors[2]),avg(errors[3]),
                  avg(errors[4]),avg(errors[5]),avg(errors[6]),
                  avg(errors[7]),avg(errors[8]),avg(errors[9])] means
        FROM recent WHERE n<=24 GROUP BY release_digest,user_id
    ), scores AS (
        SELECT release_digest,k,least(get_byte(uuid_send(user_id),0)%4,2) cohort,
            avg(means[k+5]) mae,sum(windows)::int windows
        FROM members CROSS JOIN generate_series(-4,4) k GROUP BY release_digest,k,cohort HAVING count(*)>=10
    ), chosen AS (
        SELECT DISTINCT ON(release_digest) release_digest,k FROM scores WHERE cohort=2 AND windows>=30 ORDER BY release_digest,mae,abs(k),k
    )
    SELECT c.release_digest,c.k adjustment,t0.mae::float8 original_error_ms,t.mae::float8 calibrated_error_ms,t.windows test_windows FROM chosen c
    JOIN scores v ON v.release_digest=c.release_digest AND v.k=c.k AND v.cohort=1
    JOIN scores v0 ON v0.release_digest=c.release_digest AND v0.k=0 AND v0.cohort=1
    JOIN scores t ON t.release_digest=c.release_digest AND t.k=c.k AND t.cohort=0
    JOIN scores t0 ON t0.release_digest=c.release_digest AND t0.k=0 AND t0.cohort=0
    WHERE v.mae+5000<v0.mae AND t.mae+5000<t0.mae AND v.windows>=30 AND t.windows>=30;
$$;
