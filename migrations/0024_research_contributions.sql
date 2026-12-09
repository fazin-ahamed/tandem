-- Optional research help (fictional examples only).

-- The member's choice. `answered` names the examples they've answered, so they aren't asked twice and one account
-- can't answer the same one again and again. It never says what they answered.
CREATE TABLE research_preferences (
  user_id uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
  consent_version integer NOT NULL DEFAULT 0,
  participating boolean NOT NULL DEFAULT false,
  dismissed boolean NOT NULL DEFAULT false,
  answered text[] NOT NULL DEFAULT '{}'
);

-- The answers. No account, no device, no clock time and no ordered identifier, so nothing here points at a person.
-- Someone with the whole database could still guess by timing when few people take part.
CREATE TABLE research_contributions (
  scenario_id text NOT NULL,
  scenario_version integer NOT NULL,
  response text NOT NULL CHECK (response IN ('human', 'delegated', 'both', 'insufficient', 'neither', 'not_sure')),
  schema_version integer NOT NULL,
  received_on date NOT NULL DEFAULT current_date
);
CREATE INDEX research_contributions_age ON research_contributions (received_on);
