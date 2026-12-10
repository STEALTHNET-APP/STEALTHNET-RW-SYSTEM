ALTER TABLE antishare_cases DROP CONSTRAINT IF EXISTS antishare_cases_decision_check;
ALTER TABLE antishare_cases ADD CONSTRAINT antishare_cases_decision_check
    CHECK (decision IN ('warned', 'dismissed', 'skipped', 'measured'));

CREATE TABLE IF NOT EXISTS antishare_measures (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    step text NOT NULL CHECK (step IN ('warn', 'drop', 'suspend')),
    subscription_id bigint NOT NULL REFERENCES subscriptions (id) ON DELETE CASCADE,
    score integer NOT NULL CHECK (score BETWEEN 0 AND 100),
    opening boolean NOT NULL DEFAULT false,
    hours integer CHECK (hours > 0),
    created_at timestamptz NOT NULL,
    tries integer NOT NULL DEFAULT 0 CHECK (tries >= 0),
    done_at timestamptz,
    told boolean NOT NULL DEFAULT false,
    due_at timestamptz,
    closed_at timestamptz,
    close_reason text,
    note text
);
CREATE UNIQUE INDEX IF NOT EXISTS antishare_measures_open_key ON antishare_measures (subscription_id)
    WHERE closed_at IS NULL;
CREATE INDEX IF NOT EXISTS antishare_measures_subscription_idx ON antishare_measures (subscription_id, id DESC);
CREATE INDEX IF NOT EXISTS antishare_measures_created_idx ON antishare_measures (created_at);
