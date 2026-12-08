CREATE TABLE IF NOT EXISTS node_reach_states (
    node_uuid uuid PRIMARY KEY,
    name text NOT NULL,
    state text NOT NULL DEFAULT 'unknown' CHECK (state IN ('unknown', 'open', 'blocked', 'skipped')),
    fails integer NOT NULL DEFAULT 0 CHECK (fails >= 0),
    passes integer NOT NULL DEFAULT 0 CHECK (passes >= 0),
    since timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz,
    first_fail_at timestamptz,
    blocked_at timestamptz,
    problem text,
    target text,
    notice text CHECK (notice IS NULL OR notice IN ('blocked', 'open')),
    alerted boolean NOT NULL DEFAULT false
);

CREATE TABLE IF NOT EXISTS node_reach_blocks (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    node_uuid uuid NOT NULL,
    name text NOT NULL,
    started_at timestamptz NOT NULL,
    ended_at timestamptz,
    problem text,
    CHECK (ended_at IS NULL OR ended_at >= started_at)
);

CREATE INDEX IF NOT EXISTS node_reach_blocks_time_idx ON node_reach_blocks (started_at);

CREATE UNIQUE INDEX IF NOT EXISTS node_reach_blocks_open_key ON node_reach_blocks (node_uuid)
    WHERE ended_at IS NULL;

CREATE TABLE IF NOT EXISTS node_reach_point (
    id smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    checked_at timestamptz,
    passed_at timestamptz,
    problem text,
    since timestamptz,
    fails integer NOT NULL DEFAULT 0 CHECK (fails >= 0),
    notice text CHECK (notice IS NULL OR notice IN ('stalled', 'resumed')),
    alerted boolean NOT NULL DEFAULT false
);
