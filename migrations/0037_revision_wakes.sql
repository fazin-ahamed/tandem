-- A dashboard wake means "read the latest revision". All changes to the
-- same member can share one wake until it is consumed. Durable webhook
-- deliveries are separate and must never be coalesced here.
CREATE TABLE revision_wakes (
    user_id uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    ticket bigint GENERATED ALWAYS AS IDENTITY UNIQUE
);
