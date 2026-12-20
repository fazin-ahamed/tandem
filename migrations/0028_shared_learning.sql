-- Separate from fictional examples, recorder pairing and personal training.
CREATE TABLE learning_members (
    user_id uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    joined_at timestamptz NOT NULL DEFAULT now(),
    included boolean NOT NULL DEFAULT false
);

CREATE TABLE shared_learner (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    revision bigint NOT NULL DEFAULT 0,
    generation bigint NOT NULL DEFAULT 0,
    weights jsonb,
    evaluated_at timestamptz,
    fingerprint bytea,
    training_windows integer,
    test_windows integer,
    brier double precision,
    baseline double precision
);
INSERT INTO shared_learner DEFAULT VALUES;

-- Withdrawal (including account deletion) also invalidates an in-flight fit.
CREATE FUNCTION forget_learning_member() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT OLD.included THEN
        UPDATE shared_learner SET revision = revision + 1;
        RETURN OLD;
    END IF;
    -- The low two bits select the cohort. Test members never influence weights.
    UPDATE shared_learner SET revision = revision + 1,
        weights = CASE WHEN get_byte(uuid_send(OLD.user_id),0)%4=0 THEN weights
            ELSE jsonb_set(weights, ARRAY[((get_byte(uuid_send(OLD.user_id),0)/4)%4)::text], 'null') END,
        evaluated_at = NULL, fingerprint = NULL, training_windows = NULL,
        test_windows = NULL, brier = NULL, baseline = NULL;
    RETURN OLD;
END $$;
CREATE TRIGGER learning_withdrawal AFTER DELETE ON learning_members
    FOR EACH ROW EXECUTE FUNCTION forget_learning_member();
